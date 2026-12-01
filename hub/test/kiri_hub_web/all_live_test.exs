defmodule KiriHubWeb.AllLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.{Finder, Watcher}
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint
  @png <<0x89, "PNG\r\n", 0x1A, "\n", 0::64>>

  # Two kiri, and a hub that follows every kiri (#153).
  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\nbeta\n")
    one = start_kiri(dir, "k1.sock")
    two = start_kiri(dir, "k2.sock")
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100, all: true})
    wait_until(fn -> length(Watcher.sessions()) == 2 end, 5_000)
    {:ok, dir: dir, one: one, two: two}
  end

  defp open(path) do
    {:ok, view, _} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => KiriHub.token()})
      |> live(path)

    view
  end

  defp shows(view, text), do: wait_until(fn -> render(view) =~ text end, 5_000)

  # The key the hub gave the session of a kiri.
  defp key(kiri),
    do: Enum.find_value(Watcher.sessions(), &(Finder.real(&1.socket) == Finder.real(kiri.socket) && &1.key))

  defp hello(kiri, name) do
    a = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(a, "hello", %{name: name})
    a
  end

  test "a panel a kiri; the one waiting for the person first; they come and go", %{dir: dir, one: one, two: two} do
    view = open("/all?t=#{KiriHub.token()}")
    shows(view, "2 kiri")
    html = render(view)
    assert html =~ ~r{<b class="here">all</b>}

    # Each panel opens the hub's pages on its session.
    for k <- [one, two], page <- ["/", "/fog", "/edit", "/doc"] do
      assert html =~ ~s(href="#{page}?t=#{KiriHub.token()}&amp;s=#{key(k)}")
    end

    bob = hello(two, "bob")
    shows(view, "bob")
    refute render(view) =~ "waiting for you"

    # A Claude Code session asking to allow something (#104): that panel is marked, and first.
    me = String.to_integer(System.pid())
    {:ok, _} = Raw.call(bob, "agent_state", %{agent_pid: me, agent: "claude", session_id: "s1", state: "permission"})
    shows(view, "allow?")
    html = render(view)
    assert html =~ ~r{id="s-#{key(two)}" class="session waits"}
    [first | _] = Regex.scan(~r{<section id="s-([^"]+)"}, html, capture: :all_but_first)
    assert first == [key(two)]

    # A kiri that ends takes its panel away; one that comes adds one.
    stop_kiri(one)
    shows(view, "1 kiri")
    three = start_kiri(dir, "k3.sock")
    shows(view, "2 kiri")
    assert render(view) =~ ~s(id="s-#{key(three)}")
  end

  test "a page that names a session shows that one, and its links carry it on", %{dir: dir, one: one, two: two} do
    File.write!(Path.join(dir, "d.md"), "# other\n\n[b](b.md) ![p](p.png)\n")
    File.write!(Path.join(dir, "p.png"), @png)
    hello(one, "alice")
    hello(two, "bob")
    s = key(two)
    view = open("/?t=#{KiriHub.token()}&s=#{s}")
    shows(view, "bob")
    html = render(view)
    refute html =~ "alice"
    assert html =~ ~s(href="/fog?t=#{KiriHub.token()}&amp;s=#{s}")
    assert html =~ ~s(href="/all?t=#{KiriHub.token()})

    # The files of that kiri, and its links too.
    files = open("/edit?t=#{KiriHub.token()}&s=#{s}")
    shows(files, "a.txt")
    assert render(files) =~ ~s(href="/edit?t=#{KiriHub.token()}&amp;s=#{s}&amp;path=a.txt")

    # A document's links and images (#179) carry it on too, and /file reads that kiri's directory.
    s_q = "s=#{s}"
    docs = open("/doc?t=#{KiriHub.token()}&#{s_q}&path=d.md")
    shows(docs, "other")
    html = render(docs)
    assert html =~ ~s(href="/doc?t=#{KiriHub.token()}&amp;#{s_q}&amp;path=b.md")
    assert html =~ ~s(src="/file?t=#{KiriHub.token()}&amp;#{s_q}&amp;path=p.png")

    get_file = fn s ->
      build_conn() |> Map.put(:host, "127.0.0.1") |> get("/file?t=#{KiriHub.token()}&s=#{s}&path=p.png")
    end

    assert response(get_file.(s), 200) == @png
    assert response(get_file.("nosuchkey0"), 404) =~ "no kiri session"

    # A session that is not there: the page waits for it, and another kiri does not take it.
    gone = open("/?t=#{KiriHub.token()}&s=nosuchkey0")
    shows(gone, "no kiri session")
    refute render(gone) =~ "bob"
  end

  # A project opened here (#195): its kiri started (kiri-hub's pty), its desk
  # opened; the kiri started here has `close`; only this machine's key.
  test "open a project: its kiri started, its desk; closed from here", %{dir: dir} do
    if File.exists?(KiriHub.Term.program()) do
      proj = Path.join(dir, "p2")
      File.mkdir_p!(proj)
      env = [{"XDG_STATE_HOME", Path.join(dir, "state")}]
      start_supervised!({KiriHub.Projects, file: Path.join(dir, "projects.json"), args: ["--clean"], env: env})
      Application.put_env(:kiri_hub, :desk, layout: :none)
      on_exit(fn -> Application.delete_env(:kiri_hub, :desk) end)

      view = open("/all?t=#{KiriHub.token()}")
      assert has_element?(view, "#projects form#open")
      view |> form("#open", %{dir: proj}) |> render_submit()
      {desk, _flash} = assert_redirect(view, 20_000)
      sock = Enum.find_value(Watcher.sessions(), &(Finder.real(&1.socket) =~ "hub-" && &1.socket))
      assert desk == "/desk?t=#{KiriHub.token()}&s=#{Watcher.key(sock)}"

      view = open("/all?t=#{KiriHub.token()}")
      assert has_element?(view, ".recent button", "p2")
      assert has_element?(view, "button[phx-click=close][phx-value-socket='#{sock}']")
      view |> element("button[phx-click=close][phx-value-socket='#{sock}']") |> render_click()
      wait_until(fn -> not Enum.any?(Watcher.sessions(), &(&1.socket == sock)) end, 5_000)

      {:ok, guest} = KiriHub.Invites.create("guest", false)
      on_exit(fn -> KiriHub.Invites.revoke("guest") end)

      {:ok, other, _} =
        build_conn() |> Map.put(:host, "127.0.0.1") |> put_connect_params(%{"t" => guest}) |> live("/all?t=#{guest}")

      refute has_element?(other, "#projects")
    else
      if System.get_env("CI"), do: flunk("no kiri-hub: cargo build --release")
    end
  end
end
