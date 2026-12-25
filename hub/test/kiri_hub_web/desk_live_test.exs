defmodule KiriHubWeb.DeskLiveTest do
  # The desk's page (#192): the panels, the bar that adds them, the buttons
  # of each, the dock; a terminal's panel and an editor's are LiveViews of
  # their own in the page. The shell is a stand-in that only shows what is
  # typed (see desk_test.exs); kiri-hub's pty is needed (else skipped, and
  # failed on CI).
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Desk
  alias KiriHub.Kiri.Watcher
  alias KiriHub.Term
  alias KiriHub.Test.Raw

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
    # (The grid's seven are a kiri the hub started's, #195: asked for here.)
    Application.put_env(:kiri_hub, :desk, layout: :grid, agents: "claude", shell: shown)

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

      # A memo (#199): an editor's panel of a new file under .kiri/memo.
      view |> element("#add-memo") |> render_click()
      assert has_element?(view, "#panel-p9.panel-editor .ptitle", "memo ")
      assert [memo] = Path.wildcard(Path.join(Path.dirname(c.kiri.socket), ".kiri/memo/*.md"))
      assert File.read!(memo) == ""
    end
  end

  test "+ draw: a drawing's panel, its shapes kept as they change and its picture written (#265)", c do
    if c.pty do
      {view, _} = open()
      view |> element("#add-draw") |> render_click()
      assert has_element?(view, "#panel-p8.panel-draw .ptitle", "draw ")
      assert has_element?(view, "#draw-p8[phx-hook=Draw][phx-update=ignore]")
      dir = Path.dirname(c.kiri.socket)
      assert [json] = Path.wildcard(Path.join(dir, ".kiri/sketch/*.json"))
      rel = Path.relative_to(json, dir)
      png = Path.rootname(rel) <> ".png"

      # A new one has no shapes; the names of its files come with them.
      render_hook(view, "sketch_load", %{"id" => "p8"})
      assert_reply(view, %{shapes: [], json: ^rel, png: ^png})

      box = %{"id" => "s1", "t" => "rect", "c" => "#1a1a1f", "x" => 10, "y" => 20, "w" => 300, "h" => 200}

      render_hook(view, "sketch_save", %{"id" => "p8", "doc" => %{"width" => 1600, "height" => 1000, "shapes" => [box]}})

      assert_reply(view, %{ok: true})
      assert %{"width" => 1600, "shapes" => [^box]} = Jason.decode!(File.read!(json))
      render_hook(view, "sketch_load", %{"id" => "p8"})
      assert_reply(view, %{shapes: [^box]})

      # The picture: a PNG only, beside the shapes.
      bytes = <<137, 80, 78, 71, 13, 10, 26, 10, "rest">>
      render_hook(view, "sketch_png", %{"id" => "p8", "png" => Base.encode64(bytes)})
      assert_reply(view, %{png: ^png})
      assert File.read!(Path.join(dir, png)) == bytes
      render_hook(view, "sketch_png", %{"id" => "p8", "png" => Base.encode64("GIF89a")})
      assert_reply(view, %{error: "the picture is not written: not a PNG, or too large"})

      # A picture under it: kept beside the shapes, given back on loading;
      # a JPEG in place of the PNG; not a picture: the one kept stays;
      # taken away: gone.
      base = Path.rootname(rel) <> ".base.png"
      render_hook(view, "sketch_base", %{"id" => "p8", "data" => Base.encode64(bytes)})
      assert_reply(view, %{base: ^base})
      assert File.read!(Path.join(dir, base)) == bytes
      render_hook(view, "sketch_load", %{"id" => "p8"})
      url = "data:image/png;base64," <> Base.encode64(bytes)
      assert_reply(view, %{base: ^url, base_path: ^base, height: 1000})
      render_hook(view, "sketch_base", %{"id" => "p8", "data" => Base.encode64("GIF89a")})
      assert_reply(view, %{error: "the picture under the drawing is not kept: not a PNG or a JPEG"})
      assert File.exists?(Path.join(dir, base))
      jpeg = <<0xFF, 0xD8, 0xFF, 0xE0, "rest">>
      jpg = Path.rootname(rel) <> ".base.jpg"
      render_hook(view, "sketch_base", %{"id" => "p8", "data" => Base.encode64(jpeg)})
      assert_reply(view, %{base: ^jpg})
      refute File.exists?(Path.join(dir, base))
      render_hook(view, "sketch_base", %{"id" => "p8", "data" => nil})
      assert_reply(view, %{base: nil})
      refute File.exists?(Path.join(dir, jpg))
      render_hook(view, "sketch_load", %{"id" => "p8"})
      assert_reply(view, reply)
      refute Map.has_key?(reply, :base)

      # Another panel is not a drawing: nothing written.
      render_hook(view, "sketch_save", %{"id" => "p1", "doc" => %{"shapes" => []}})
      assert_reply(view, %{error: "not kept: no drawing's panel p1"})

      # Closed without asking (no terminal stops); its files stay.
      refute has_element?(view, "#panel-p8 [data-confirm]")
      render_click(view, "close", %{"id" => "p8"})
      refute has_element?(view, "#panel-p8")
      assert File.exists?(json)
    end
  end

  test "+ AI: the service picked and the arguments written, typed as the grid types it (#200)", c do
    if c.pty do
      {view, _} = open()
      sock = Watcher.current()
      refute has_element?(view, "#pick-agent")
      view |> element("#add-agent") |> render_click()
      for l <- ["Claude Code", "Antigravity", "Codex CLI"], do: assert(has_element?(view, "#pick-agent label", l))

      # One line only: it is typed into a shell.
      view |> form("#pick-agent", %{"service" => "codex", "args" => "--a\n--b"}) |> render_submit()
      assert render(view) =~ "the arguments are one line"
      refute has_element?(view, "#panel-p8")

      view |> form("#pick-agent", %{"service" => "codex", "args" => " --model o3 "}) |> render_submit()
      assert has_element?(view, "#panel-p8.panel-agent .ptitle", "5 codex")
      refute has_element?(view, "#pick-agent")
      shown = fn -> elem(Term.attach(sock, "p8"), 1) end
      wait_until(fn -> shown.() =~ "KIRI_CELL=5 KIRI_AGENT=codex codex --model o3" end, 5_000)

      # The last pick, for the next; cancel closes the strip.
      view |> element("#add-agent") |> render_click()
      assert has_element?(view, ~s(#pick-agent input[value=codex][checked]))
      assert has_element?(view, ~s(#pick-agent input[name=args][value="--model o3"]))
      view |> element("#pick-agent button", "cancel") |> render_click()
      refute has_element?(view, "#pick-agent")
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
      editor = find_live_child(view, "live-p5-#{:erlang.phash2({"a.txt", nil})}")
      assert has_element?(editor, "[phx-hook=Editor][data-events=':p5']")
    end
  end

  test "the status panel: the hub's page; an agent brings up its panel, a file its editor", c do
    if c.pty do
      agent = Raw.start!(c.kiri.socket)
      {:ok, _} = Raw.call(agent, "hello", %{name: "ann", role: "agent", cell: "2", place: "desk"})
      {:ok, _} = Raw.call(agent, "get_lines", %{path: "a.txt", start: 0, end: 1})
      # An agent of the Ghostty grid's cell 3: the desk's panel 3 is not its.
      grid = Raw.start!(c.kiri.socket)
      {:ok, _} = Raw.call(grid, "hello", %{name: "bob", role: "agent", cell: "3"})
      {view, _} = open()
      status = find_live_child(view, "live-p6")
      wait_until(fn -> has_element?(status, "button.goto[phx-value-cell='2']", "ann") end, 5_000)
      assert render(status) =~ "bob"
      refute has_element?(status, "button.goto[phx-value-cell='3']")
      render_click(view, "min", %{"id" => "p2"})
      assert has_element?(view, "#panel-p2.min")

      status |> element("button.goto[phx-value-cell='2']", "ann") |> render_click()
      wait_until(fn -> not has_element?(view, "#panel-p2.min") end, 2_000)
      assert_push_event(view, "desk-focus", %{id: "p2"})

      # Its file: the editor's panel of a.txt (p5) to the front.
      status |> element("button.goto[phx-click='edit']", "a.txt") |> render_click()
      assert_push_event(view, "desk-focus", %{id: "p5"})
      assert length(Enum.filter(KiriHub.Desk.join(Watcher.current()), &(&1.kind == "editor"))) == 1
      # No bar, no keys: the page in the panel.
      refute has_element?(status, "nav")
      refute has_element?(status, "#keys")
    end
  end

  test "the lookout's panel: what to ask it, typed into its terminal; the project's focus file", c do
    if c.pty do
      {view, _} = open()
      sock = Watcher.current()
      for a <- KiriHub.Lookout.asks(), do: assert(has_element?(view, "#ask-p7 button[phx-value-key=#{a.key}]", a.label))
      refute has_element?(view, "#panel-p1 .lookoutask")
      # Its panel is a lookout before its bridge connects (at its first tool).
      status = find_live_child(view, "live-p6")
      wait_until(fn -> has_element?(status, ".lookouthint", "looks when asked") end, 5_000)

      # The request, then its Enter (after a moment: not as one pasted line).
      view |> element("#ask-p7 button[phx-value-key=now]") |> render_click()
      text = KiriHub.Lookout.ask("now")
      shown = fn -> elem(Term.attach(sock, "p7"), 1) end
      wait_until(fn -> shown.() =~ text end, 5_000)

      # The focus file: made from the template, in an editor's panel.
      dir = Path.dirname(c.kiri.socket)
      file = Path.join(dir, KiriHub.Lookout.focus_file())
      refute File.exists?(file)
      view |> element("#ask-p7 button[phx-value-key=focus]") |> render_click()
      assert File.read!(file) == KiriHub.Lookout.template()
      wait_until(fn -> Enum.any?(KiriHub.Desk.join(sock), &(&1.path == KiriHub.Lookout.focus_file())) end, 2_000)
    end
  end

  test "+ web: an app on this machine in a frame; its address, its answer, the relay, reloaded on a save (#225, #226)",
       c do
    if c.pty do
      {view, _} = open()
      sock = Watcher.current()
      refute has_element?(view, "#web-address")
      view |> element("#add-web") |> render_click()
      assert has_element?(view, ~s(#web-address input[name=url][value="http://localhost:"]))

      # Not another host's.
      view |> form("#web-address", %{"url" => "http://example.com/"}) |> render_submit()
      assert render(view) =~ "a web panel shows"
      refute has_element?(view, "#panel-p8")

      url = app([{"X-Frame-Options", "SAMEORIGIN"}])
      view |> form("#web-address", %{"url" => url}) |> render_submit()
      refute has_element?(view, "#web-address")
      assert has_element?(view, "#panel-p8.panel-web .ptitle", "web " <> String.replace(url, "http://", ""))
      assert has_element?(view, "#panel-p8 iframe[sandbox]")
      assert has_element?(view, "#panel-p8 a[target=_blank]")

      # Its app keeps out of frames: through the relay at once (#226), on
      # the page's host, with the relay's key (not the hub's).
      relayed = fn -> Enum.find(Desk.join(sock), &(&1.id == "p8")).relay end
      wait_until(fn -> is_map(relayed.()) end, 5_000)
      %{port: rport, key: key} = relayed.()
      through = "http://127.0.0.1:#{rport}/?kiri_relay=#{key}"
      wait_until(fn -> has_element?(view, ~s(#panel-p8 iframe[src="#{through}"])) end, 5_000)
      assert has_element?(view, ~s(#panel-p8 a[href="#{through}"]))
      assert has_element?(view, "#panel-p8 button.on", "relay :#{rport}")
      refute has_element?(view, "#panel-p8 .webnote")

      # Turned off: the app's own address, and the panel says why it is not
      # framed; it stays off for the person's next address.
      view |> element("#panel-p8 button", "relay") |> render_click()
      assert has_element?(view, ~s(#panel-p8 iframe[src="#{url}"]))
      assert has_element?(view, "#panel-p8 .webnote", "X-Frame-Options: SAMEORIGIN")
      assert relayed.() == :off

      # Another address: asked again.
      other = app([])
      view |> form("#panel-p8 .webbar", %{"panel" => "p8", "url" => other}) |> render_submit()
      assert has_element?(view, ~s(#panel-p8 iframe[src="#{other}"]))
      wait_until(fn -> not has_element?(view, "#panel-p8 .webnote") end, 5_000)

      # On by hand (a browser on another machine): the relay to that address.
      view |> element("#panel-p8 button", "relay") |> render_click()
      %{port: rport, key: key, pid: relay} = relayed.()
      assert has_element?(view, ~s(#panel-p8 iframe[src="http://127.0.0.1:#{rport}/?kiri_relay=#{key}"]))
      ref = Process.monitor(relay)

      # Reloaded on a save only when it says so.
      Phoenix.PubSub.broadcast(KiriHub.PubSub, KiriHub.Kiri.Session.topic(sock), {:kiri, sock, {:saved, "a.txt"}})
      refute_push_event(view, "reload:p8", %{}, 200)
      view |> element("#panel-p8 button", "on save") |> render_click()
      assert has_element?(view, "#panel-p8 button.on", "on save")
      Phoenix.PubSub.broadcast(KiriHub.PubSub, KiriHub.Kiri.Session.topic(sock), {:kiri, sock, {:saved, "a.txt"}})
      assert_push_event(view, "reload:p8", %{})

      # No terminal to stop: closed without asking.
      refute has_element?(view, "#panel-p8 [data-confirm]")
      render_click(view, "close", %{"id" => "p8"})
      refute has_element?(view, "#panel-p8")
      # Its relay with it.
      assert_receive {:DOWN, ^ref, :process, _, _}, 2_000
    end
  end

  # An app on this machine: every request answered with `headers`.
  defp app(headers) do
    {:ok, l} = :gen_tcp.listen(0, [:binary, active: false, ip: {127, 0, 0, 1}])
    {:ok, port} = :inet.port(l)
    spawn_link(fn -> serve(l, headers) end)
    "http://127.0.0.1:#{port}/"
  end

  defp serve(l, headers) do
    with {:ok, c} <- :gen_tcp.accept(l) do
      _ = :gen_tcp.recv(c, 0, 2_000)
      more = Enum.map_join(headers, fn {k, v} -> "#{k}: #{v}\r\n" end)
      :gen_tcp.send(c, "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n" <> more <> "\r\nhi")
      :gen_tcp.close(c)
      serve(l, headers)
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
