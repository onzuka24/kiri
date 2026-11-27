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
    File.write!(Path.join(dir, "d.md"), "# d\n\n```mermaid\ngraph TD\n  A-->B\n```\n")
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

  test "edits, saves, the deep fog and the agents come to the page", %{alice: alice} do
    view = open()
    shows(view, "a.txt")
    shows(view, "alice")
    assert render(view) =~ "1 agent:"
    assert render(view) =~ "no changes"

    edit(alice, "a.txt", 0, 0, 5, "ALPHA")
    shows(view, "+ALPHA")
    html = render(view)
    assert html =~ "-alpha"
    # Each line of the diff opens the editor at its line (#160); so does the agent's file.
    assert html =~ ~r{<a class="add" href="/edit\?t=[^"]*&amp;path=a.txt&amp;line=1">\+ALPHA}
    assert html =~ ~r{<a class="hunk" href="/edit\?t=[^"]*&amp;line=1">@@}
    assert html =~ ~r{<a href="/edit\?t=[^"]*&amp;path=a.txt">a.txt</a>}
    # The changed line is lit (its time is in the map's data).
    assert [_, heat] = Regex.run(~r/data-heat="([^"]*)"/, html)
    assert heat =~ ~r/\[\[0,\d+\]\]/

    # A save moves no version: the page still learns of it.
    {:ok, _} = Raw.call(alice, "save", %{path: "a.txt"})
    shows(view, "no changes")

    {:ok, _} = Raw.call(alice, "fog", %{enter: true})
    shows(view, ~s(id="fogbadge" class="on"))
    edit(alice, "a.txt", 1, 0, 4, "BETA")
    wait_until(fn -> render(view) =~ ~r{path=a.txt">a.txt</a> \+1 −1} end, 5_000)
    {:ok, _} = Raw.call(alice, "fog", %{clear: true})
    shows(view, ">off</span>")
  end

  test "what ghosts report, and the diagrams of Markdown files", %{kiri: k, alice: alice} do
    view = open()
    ghost = Raw.start!(k.socket)
    {:ok, _} = Raw.call(ghost, "hello", %{name: "g", role: "ghost"})
    item = %{path: "a.txt", line: 2, col: 1, severity: "warning", text: "beta <b>is</b> stale"}
    {:ok, _} = Raw.call(ghost, "report", %{items: [item]})
    shows(view, "ghost g:")
    html = render(view)
    assert html =~ "1 found"
    # The text goes in as text.
    assert html =~ "a.txt:2:1 warning: beta &lt;b&gt;is&lt;/b&gt; stale"

    # Reading a file opens it in kiri (in the background): it is a buffer.
    {:ok, _} = Raw.call(alice, "get_text", %{path: "d.md"})
    shows(view, "d.md#1")
    assert render(view) =~ ~s(data-src="graph TD\n  A--&gt;B")
  end

  test "three pages, one connection to kiri; the page says when kiri ends", %{kiri: k, alice: alice} do
    views = for _ <- 1..3, do: open()
    for v <- views, do: shows(v, "a.txt")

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
