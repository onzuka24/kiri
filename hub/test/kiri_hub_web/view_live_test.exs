defmodule KiriHubWeb.ViewLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\nbeta\n")
    kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "alice"})
    {:ok, dir: dir, kiri: kiri, alice: alice}
  end

  defp open do
    {:ok, view, _} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => KiriHub.token()})
      |> live("/?t=#{KiriHub.token()}")

    view
  end

  defp shows(view, text), do: wait_until(fn -> render(view) =~ text end, 5_000)

  defp edit(alice, path, line, from, to, text) do
    {:ok, _} =
      Raw.call(alice, "edit", %{path: path, start: %{line: line, col: from}, end: %{line: line, col: to}, text: text})
  end

  test "a connection's note comes first, as in kiri --status (#256)", %{alice: alice} do
    view = open()
    shows(view, "alice")
    refute has_element?(view, ".vnote")
    {:ok, _} = Raw.call(alice, "note", %{text: "書く ▸ 見直す"})
    wait_until(fn -> has_element?(view, "#now .vnote", "書く ▸ 見直す") end, 5_000)
    {:ok, _} = Raw.call(alice, "note", %{text: nil})
    wait_until(fn -> not has_element?(view, ".vnote") end, 5_000)
  end

  test "edits, saves, the deep fog and the agents come to the page", %{alice: alice} do
    view = open()
    shows(view, "alice")
    html = render(view)
    assert html =~ "1 agent:"
    assert html =~ "no changes"
    # The hub's pages in a row, each with the page's key (#172).
    assert html =~ ~r{<b class="here">now</b>}
    for page <- ["/fog", "/doc", "/edit"], do: assert(html =~ ~s(href="#{page}?t=#{KiriHub.token()}"))
    # The chat rooms' link is hidden but on their own pages.
    refute html =~ ~s(href="/chat?)
    refute html =~ "waiting for you"

    edit(alice, "a.txt", 0, 0, 5, "ALPHA")
    shows(view, "+ALPHA")
    html = render(view)
    assert html =~ "-alpha"
    # Each line of the diff opens the editor at its line (#160); so does its summary.
    assert html =~ ~r{<a class="add" href="/edit\?t=[^"]*&amp;path=a.txt&amp;line=1">\+ALPHA}
    assert html =~ ~r{<a class="hunk" href="/edit\?t=[^"]*&amp;line=1">@@}
    assert html =~ ~r{<span class="add">\+1</span>\s*<span class="del">−1</span>}
    # The diff stays closed until the person opens it.
    refute html =~ ~r{<details id="diff-[^"]*"[^>]*\sopen(=|\s|>)}
    # The buffer unsaved is a notice of kiri's (#43): it waits for the person.
    shows(view, "waiting for you")
    assert render(view) =~ ~r{buffers with changes not written: 1}

    # A save moves no version: the page still learns of it.
    {:ok, _} = Raw.call(alice, "save", %{path: "a.txt"})
    shows(view, "no changes")
    wait_until(fn -> not (render(view) =~ "waiting for you") end, 3_000)

    # A Claude Code session asking to allow something waits for the person (#104).
    me = String.to_integer(System.pid())
    {:ok, _} = Raw.call(alice, "agent_state", %{agent_pid: me, agent: "claude", session_id: "s1", state: "permission"})
    shows(view, "waiting for you")
    assert render(view) =~ "allow?"

    {:ok, _} = Raw.call(alice, "fog", %{enter: true})
    shows(view, ~s(id="fogbadge" class="on"))
    edit(alice, "a.txt", 1, 0, 4, "BETA")
    wait_until(fn -> render(view) =~ ~r{path=a.txt">a.txt</a> \+1 −1} end, 5_000)
    {:ok, _} = Raw.call(alice, "fog", %{clear: true})
    shows(view, ">off</span>")
  end

  test "what lookouts report", %{kiri: k} do
    view = open()
    # For someone new to it: how to have one, then that it looks when asked.
    shows(view, "no lookout:")
    lookout = Raw.start!(k.socket)
    {:ok, _} = Raw.call(lookout, "hello", %{name: "g", role: "lookout"})
    shows(view, "a lookout looks when asked")
    item = %{path: "a.txt", line: 2, col: 1, severity: "warning", text: "beta <b>is</b> stale"}
    {:ok, _} = Raw.call(lookout, "report", %{items: [item]})
    # The lookout's line comes with its `hello` ("nothing found"), the report after.
    shows(view, "1 found")
    html = render(view)
    assert html =~ "lookout g:"
    refute html =~ "looks when asked"
    # The text goes in as text.
    assert html =~ "a.txt:2:1 warning: beta &lt;b&gt;is&lt;/b&gt; stale"
  end

  test "three pages, one connection to kiri; the page says when kiri ends", %{kiri: k, alice: alice} do
    views = for _ <- 1..3, do: open()
    for v <- views, do: shows(v, "alice")

    {:ok, %{"agents" => agents}} = Raw.call(alice, "agents")
    assert [%{"role" => "viewer"}] = Enum.filter(agents, &(&1["name"] == "kiri hub"))
    assert [_] = Registry.lookup(KiriHub.Kiri.Registry, {:view, Watcher.current()})

    edit(alice, "a.txt", 0, 0, 5, "ALPHA")
    for v <- views, do: shows(v, "+ALPHA")

    stop_kiri(k)
    for v <- views, do: shows(v, "the kiri session has ended")
  end

  test "the person at this machine gives keys on the page, and takes them back (#154, #161)" do
    on_exit(fn -> for n <- ["ken", "mia"], do: KiriHub.Invites.revoke(n) end)
    view = open()
    other = open()
    assert render(view) =~ "keys for other machines (0)"

    html = view |> form("#invite", %{"name" => "ken", "write" => "true"}) |> render_submit()
    [_, url] = Regex.run(~r/value="(http:\/\/127\.0\.0\.1:\d+\/\?t=[^"]+)"/, html)
    key = URI.decode_query(URI.parse(url).query)["t"]
    assert KiriHub.Invites.find(key) == %{name: "ken", write: true}
    assert html =~ "may write"
    assert html =~ "ssh -N -L"

    # Another page of this machine's lists ken too, without his key.
    shows(other, "keys for other machines (1)")
    refute render(other) =~ key

    view |> form("#invite", %{"name" => "mia"}) |> render_submit()
    assert KiriHub.Invites.list() |> Enum.find(&(&1.name == "mia")) |> Map.get(:write) == false
    assert view |> form("#invite", %{"name" => "local"}) |> render_submit() =~ "the person at this machine"

    view |> element("button[phx-value-name=ken]") |> render_click()
    assert KiriHub.Invites.find(key) == nil
    refute render(view) =~ key
    shows(other, "keys for other machines (1)")
  end

  test "a page opened with someone else's key gives no keys" do
    on_exit(fn -> for n <- ["ken", "eve"], do: KiriHub.Invites.revoke(n) end)
    {:ok, writer} = KiriHub.Invites.create("ken", true)

    {:ok, view, _} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => writer})
      |> live("/?t=#{writer}")

    refute render(view) =~ "keys for other machines"
    render_submit(view, "invite", %{"name" => "eve", "write" => "true"})
    render_click(view, "revoke", %{"name" => "ken"})
    refute Enum.any?(KiriHub.Invites.list(), &(&1.name == "eve"))
    assert KiriHub.Invites.find(writer) == %{name: "ken", write: true}
  end
end
