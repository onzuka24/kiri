defmodule KiriHubWeb.DeskLiveTest do
  # The desk's page (#192): the panels, the bar that adds them, the buttons
  # of each, the dock; a terminal's panel and an editor's are LiveViews of
  # their own in the page. The shell is a stand-in that only shows what is
  # typed (see desk_test.exs); kiri-hub's pty is needed (else skipped, and
  # failed on CI).
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Term

  @endpoint KiriHubWeb.Endpoint

  setup do
    unless File.exists?(Term.program()) do
      if System.get_env("CI"), do: flunk("no kiri-hub at #{Term.program()}: cargo build --release")
    end

    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\n")
    shown = Path.join(dir, "shown")
    File.write!(shown, "#!/bin/sh\nexec cat\n")
    File.chmod!(shown, 0o755)
    kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    Application.put_env(:kiri_hub, :desk, agents: "claude", shell: shown)

    # (The desk and its terminals go with the kiri, at the test's end.)
    on_exit(fn -> Application.delete_env(:kiri_hub, :desk) end)

    {:ok, kiri: kiri, pty: File.exists?(Term.program())}
  end

  defp open(key \\ KiriHub.token()) do
    {:ok, view, html} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => key, "name" => "hana"})
      |> live("/desk?t=" <> key)

    {view, html}
  end

  test "the grid's seven panels; added, hidden in the dock, back, closed", c do
    if c.pty do
      {view, html} = open()
      for t <- ["1 claude", "4 claude", "edit a.txt", "S status", "L lookout"], do: assert(html =~ t)
      assert has_element?(view, "#panel-p1 .panelbar[data-drag]")
      assert has_element?(view, "#panel-p7.panel-lookout")

      view |> element("#add-shell") |> render_click()
      assert has_element?(view, "#panel-p8.panel-shell", "shell 1")

      render_click(view, "min", %{"id" => "p8"})
      assert has_element?(view, "#panel-p8.min")
      assert has_element?(view, ".dock button", "shell 1")
      render_click(view, "restore", %{"id" => "p8"})
      refute has_element?(view, "#panel-p8.min")

      render_click(view, "max", %{"id" => "p8"})
      assert has_element?(view, "#panel-p8.max")
      render_hook(view, "place", %{"id" => "p8", "x" => 0.5, "y" => 0.5, "w" => 0.25, "h" => 0.25})
      assert view |> element("#panel-p8") |> render() =~ "left: 50.0%; top: 50.0%; width: 25.0%; height: 25.0%"
      refute has_element?(view, "#panel-p8.max")

      render_click(view, "close", %{"id" => "p8"})
      refute has_element?(view, "#panel-p8")
    end
  end

  test "a terminal's panel: what it showed, and what is typed", c do
    if c.pty do
      {view, _} = open()
      term = find_live_child(view, "live-p1")
      # (The watcher's name of the socket, as the page has it.)
      sock = Watcher.current()
      shown = fn -> elem(Term.attach(sock, "p1"), 1) end
      wait_until(fn -> shown.() =~ "KIRI_CELL=1 KIRI_AGENT=claude claude" end, 5_000)
      render_hook(term, "attach", %{})
      assert_reply(term, %{d: d, e: e})
      assert Base.decode64!(d) =~ "KIRI_CELL=1" and e == byte_size(Base.decode64!(d))
      render_hook(term, "input", %{"d" => "typed here\r"})
      wait_until(fn -> shown.() =~ "typed here" end, 5_000)
      render_hook(term, "resize", %{"cols" => 100, "rows" => 30})
      # The editor's panel is the editor, in the panel.
      editor = find_live_child(view, "live-p5-#{:erlang.phash2("a.txt")}")
      assert has_element?(editor, "[phx-hook=Editor][data-events=':p5']")
    end
  end

  test "only the person at this machine has the desk", c do
    if c.pty do
      {:ok, key} = KiriHub.Invites.create("guest", true)
      # The keys outlive the test: another test lists them (invites_test).
      on_exit(fn -> KiriHub.Invites.revoke("guest") end)
      {view, _} = open(key)
      assert render(view) =~ "the desk is for the person at this machine"
      refute has_element?(view, ".panel")
    end
  end
end
