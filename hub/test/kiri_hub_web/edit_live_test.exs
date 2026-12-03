defmodule KiriHubWeb.EditLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Plug.Conn, only: [get_resp_header: 2]
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\nbeta\n")
    File.mkdir_p!(Path.join(dir, "sub"))
    File.write!(Path.join(dir, "sub/b.txt"), "b\n")
    System.cmd("git", ["init", "-q"], cd: dir)
    System.cmd("git", ["add", "a.txt", "sub/b.txt"], cd: dir)
    kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "alice"})
    {:ok, dir: dir, kiri: kiri, alice: alice}
  end

  defp open(query, name \\ nil, key \\ KiriHub.token()) do
    {:ok, view, html} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => key, "name" => name})
      |> live("/edit?" <> URI.encode_query([t: key] ++ query))

    {view, html}
  end

  defp push(view, version, changes) do
    update = %{"clientID" => "c1", "changes" => changes}
    render_hook(view, "push", %{"version" => version, "updates" => [update], "changes" => changes})
  end

  defp text(alice) do
    {:ok, got} = Raw.call(alice, "get_text", %{path: "a.txt"})
    got["text"]
  end

  defp on?(alice, name) do
    {:ok, %{"toggles" => list}} = Raw.call(alice, "toggles")
    Enum.find(list, &(&1["name"] == name))["on"]
  end

  defp agents(alice) do
    {:ok, %{"agents" => agents}} = Raw.call(alice, "agents")
    agents
  end

  test "lists the files a folder at a time: those open in kiri on top, then its folders and files", c do
    File.write!(Path.join(c.dir, "z.txt"), "z\n")
    System.cmd("git", ["add", "z.txt"], cd: c.dir)
    {view, _} = open([])
    html = render(view)
    # At the top: a.txt open in kiri, the folder sub/, then z.txt (a.txt not again).
    assert html =~ ~r/class="open".*path=a\.txt.*class="dir".*sub\/.*class="file".*path=z\.txt/s
    assert length(String.split(html, "path=a.txt")) == 2

    # In sub/: b.txt, and the path back.
    html = view |> element("li.dir a", "sub/") |> render_click()
    assert html =~ ~r/class="file"[^>]*>\s*<a href="[^"]*path=sub%2Fb\.txt"[^>]*>b\.txt</
    refute html =~ "path=a.txt"
    html = view |> element("#crumbs a", Path.basename(c.dir)) |> render_click()
    assert html =~ "path=a.txt"

    # Typed: every file whose path has it.
    assert render_change(view, "filter", %{"q" => "sub"}) =~ "sub/b.txt"
    refute render_change(view, "filter", %{"q" => "sub"}) =~ ~r/path=a\.txt/
  end

  defp git(dir, args), do: System.cmd("git", ["-c", "user.name=t", "-c", "user.email=t@t" | args], cd: dir)

  test "files not added yet, and the git worktrees under kiri's directory, listed by their own git", c do
    File.write!(Path.join(c.dir, "new.txt"), "n\n")
    git(c.dir, ["commit", "-qm", "first"])
    {_, 0} = git(c.dir, ["worktree", "add", "-q", "-b", "w1", ".claude/worktrees/w1"])
    wt = Path.join(c.dir, ".claude/worktrees/w1")
    File.write!(Path.join(wt, "made.md"), "# made\n")

    {view, _} = open([])
    html = render(view)
    assert html =~ "path=new.txt"
    # The worktree, by its branch (its own files not in kiri's list yet).
    assert html =~
             ~r/class="worktree"[^>]*>\s*<a[^>]*phx-value-dir="\.claude\/worktrees\/w1"[^>]*>\.claude\/worktrees\/w1 \(w1\)/

    refute html =~ "made.md"

    html = view |> element("li.worktree a") |> render_click()
    assert html =~ "path=.claude%2Fworktrees%2Fw1%2Fmade.md"
    assert html =~ "path=.claude%2Fworktrees%2Fw1%2Fa.txt"
    assert html =~ ~s(phx-value-dir=".claude/worktrees/w1/sub")
    # And by the way of its folders too.
    html = render_click(view, "dir", %{"dir" => ".claude/worktrees"})
    assert html =~ ~s(phx-value-dir=".claude/worktrees/w1")
  end

  test "the files git ignores, every one, once asked for: in the folders and the filter, and in a worktree", c do
    File.write!(Path.join(c.dir, ".gitignore"), "local/\n*.log\n")
    File.mkdir_p!(Path.join(c.dir, "local/deep"))
    File.write!(Path.join(c.dir, "local/deep/kept.txt"), "k\n")
    File.write!(Path.join(c.dir, "sub/run.log"), "l\n")
    git(c.dir, ["add", ".gitignore"])
    git(c.dir, ["commit", "-qm", "first"])
    {_, 0} = git(c.dir, ["worktree", "add", "-q", "-b", "w2", "wt"])
    File.write!(Path.join(c.dir, "wt/out.log"), "o\n")

    {view, _} = open([])
    refute render(view) =~ "local/"
    refute render_change(view, "filter", %{"q" => "kept"}) =~ "kept.txt"
    render_change(view, "filter", %{"q" => ""})

    html = render_click(view, "ignored", %{})
    assert html =~ ~r/class="dir ignored"[^>]*>\s*<a[^>]*phx-value-dir="local"/
    assert html =~ ~r/ignored too<span> \(2\)/
    assert render_change(view, "filter", %{"q" => "kept"}) =~ "path=local%2Fdeep%2Fkept.txt"
    html = render_click(view, "dir", %{"dir" => "sub"})
    assert html =~ ~r/class="file ignored"[^>]*>\s*<a[^>]*path=sub%2Frun\.log/
    # A worktree's own, when opened.
    assert render_click(view, "dir", %{"dir" => "wt"}) =~ "path=wt%2Fout.log"

    # Asked no more.
    refute render_click(view, "ignored", %{}) =~ "out.log"
  end

  test "preview: a document in the documents' page, an HTML page by itself in its own sandbox", c do
    File.write!(Path.join(c.dir, "notes.md"), "# notes\n")
    {_, html} = open(path: "notes.md")
    assert html =~ ~r/id="preview"[^>]*href="\/doc\?[^"]*path=notes\.md"/
    {_, html} = open(path: "a.txt")
    refute html =~ ~s(id="preview")

    site = Path.join(c.dir, "site")
    File.mkdir_p!(Path.join(site, "css"))
    File.write!(Path.join(site, "index.html"), ~s(<link rel="stylesheet" href="css/s.css"><script>1</script>))
    File.write!(Path.join(site, "css/s.css"), "body { color: red }")
    {view, _} = open(path: "site/index.html")
    [_, url] = Regex.run(~r/id="preview"[^>]*href="([^"]+)"/, render(view))
    url = String.replace(url, "&amp;", "&")
    assert url =~ ~r"^/raw/[^/?]+/site/index\.html$"
    refute url =~ KiriHub.token()

    conn = build_conn() |> Map.put(:host, "127.0.0.1") |> get(url)
    assert conn.status == 200 and conn.resp_body =~ "<script>1</script>"
    assert get_resp_header(conn, "content-type") == ["text/html; charset=utf-8"]
    [csp] = get_resp_header(conn, "content-security-policy")
    assert csp =~ "sandbox allow-scripts" and not (csp =~ "allow-same-origin")
    assert get_resp_header(conn, "referrer-policy") == ["no-referrer"]

    # Its CSS by the relative path; nothing above the directory; a key made up.
    base = String.replace_suffix(url, "site/index.html", "")
    css = build_conn() |> Map.put(:host, "127.0.0.1") |> get(base <> "site/css/s.css")
    assert css.status == 200 and css.resp_body =~ "color: red"
    assert (build_conn() |> Map.put(:host, "127.0.0.1") |> get(base <> "..%2F..%2Fetc%2Fhosts")).status in [403, 404]
    assert (build_conn() |> Map.put(:host, "127.0.0.1") |> get(base <> "site/../../x")).status in [403, 404]
    assert (build_conn() |> Map.put(:host, "127.0.0.1") |> get("/raw/made-up/site/index.html")).status == 403
  end

  test "preview: an image or a PDF, by itself, and no editor for it", c do
    png = <<0x89, "PNG\r\n", 0x1A, "\n", 0::64>>
    File.write!(Path.join(c.dir, "pic.png"), png)
    File.write!(Path.join(c.dir, "fig.svg"), ~s(<svg xmlns="http://www.w3.org/2000/svg"/>))
    File.write!(Path.join(c.dir, "doc.pdf"), "%PDF-1.4\n%%EOF\n")

    for {file, type, sandboxed} <- [
          {"pic.png", "image/png", true},
          {"fig.svg", "image/svg+xml", true},
          {"doc.pdf", "application/pdf", false}
        ] do
      {view, _} = open(path: file)
      html = render(view)
      refute html =~ ~s(id="editor")
      refute html =~ "read only"
      assert html =~ "open #{file} in a new tab"
      [_, url] = Regex.run(~r/id="preview"[^>]*href="([^"]+)"/, html)
      assert url =~ ~r"^/raw/[^/?]+/#{Regex.escape(file)}$"

      conn = build_conn() |> Map.put(:host, "127.0.0.1") |> get(url)
      assert conn.status == 200 and get_resp_header(conn, "content-type") == [type]
      csp = conn |> get_resp_header("content-security-policy") |> Enum.join()
      assert String.contains?(csp, "sandbox") == sandboxed
      assert get_resp_header(conn, "referrer-policy") == ["no-referrer"]
    end

    # Not opened in kiri either (a PDF would be a buffer of bytes).
    {:ok, st} = Raw.call(c.alice, "state")
    refute Enum.any?(st["buffers"], &(&1["path"] =~ ~r/\.(png|svg|pdf)$/))
  end

  test "preview of a key taken back opens no more", c do
    on_exit(fn -> KiriHub.Invites.revoke("bob") end)
    {:ok, key} = KiriHub.Invites.create("bob", false)
    File.write!(Path.join(c.dir, "p.html"), "<p>hi</p>")
    {view, _} = open([path: "p.html"], nil, key)
    [_, url] = Regex.run(~r/id="preview"[^>]*href="([^"]+)"/, render(view))
    assert (build_conn() |> Map.put(:host, "127.0.0.1") |> get(url)).status == 200
    KiriHub.Invites.revoke("bob")
    assert (build_conn() |> Map.put(:host, "127.0.0.1") |> get(url)).status == 403
  end

  # A project of more files than the list shows: the rest is said, and the
  # filter finds them (920 files once lost their last, deep paths unsaid).
  test "more files than the list shows: how many more, and the filter reaches them", %{dir: dir} do
    many = Path.join(dir, "deep/and/long/paths")
    File.mkdir_p!(many)
    for n <- 1..600, do: File.write!(Path.join(many, "f#{String.pad_leading("#{n}", 4, "0")}.md"), "")
    System.cmd("git", ["add", "deep"], cd: dir)

    {view, _} = open([])
    # At the top: the folders deep/ and sub/, and a.txt.
    refute render(view) =~ "more:"
    # In the folder of the 600: 500 shown, 100 more.
    html = render_click(view, "dir", %{"dir" => "deep/and/long/paths"})
    assert html =~ "100 more: type to narrow the list"
    assert html =~ "f0500.md"
    refute html =~ "f0600.md"

    # Typed: the 600, and the same.
    assert render_change(view, "filter", %{"q" => ".md"}) =~ "100 more: type"
    html = render_change(view, "filter", %{"q" => "f0600"})
    assert html =~ "deep/and/long/paths/f0600.md"
    refute html =~ "more: type"
  end

  test "the editor's page loads the editor, and only that page", %{} do
    {_view, html} = open(path: "a.txt")
    assert html =~ "/assets/editor.js"
    {:ok, _, window} = build_conn() |> Map.put(:host, "127.0.0.1") |> live("/?t=#{KiriHub.token()}")
    refute window =~ "/assets/editor.js"
  end

  test "typing, kiri's changes, undo and save go between the page and kiri", %{alice: alice, dir: dir} do
    {view, _} = open([path: "a.txt"], "carol")
    render_hook(view, "doc", %{})
    assert_reply(view, %{text: "alpha\nbeta", version: 0, writable: true})

    # The person is in kiri as a resident, by the name the page gave.
    assert Enum.any?(agents(alice), &(&1["name"] == "carol" and &1["role"] == "resident"))

    push(view, 0, [5, [0, "!"], 5])
    assert_reply(view, %{ok: true})
    assert_push_event(view, "updates", %{from: 0, updates: [%{"clientID" => "c1"}]})
    assert text(alice) == "alpha!\nbeta"
    wait_until(fn -> render(view) =~ ~s(id="modified") end, 3_000)

    # An agent's edit comes to the page as an update of "kiri".
    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.txt", start: %{line: 1, col: 0}, end: %{line: 1, col: 4}, text: "BETA"})

    kiri = %{"clientID" => "kiri", "changes" => [7, [4, "BETA"]]}
    assert_push_event(view, "updates", %{from: 1, updates: [^kiri]}, 2_000)

    # A push at the old version is refused; the page rebases and sends again.
    push(view, 1, [11, [0, "?"]])
    assert_reply(view, %{ok: false, stale: true})

    # Undo is kiri's: the newest change first, the agent's here.
    render_hook(view, "undo", %{})
    assert_reply(view, %{})
    wait_until(fn -> text(alice) == "alpha!\nbeta" end, 2_000)

    render_hook(view, "save", %{})
    assert_reply(view, %{})
    assert File.read!(Path.join(dir, "a.txt")) == "alpha!\nbeta\n"
    wait_until(fn -> not (render(view) =~ ~s(id="modified")) end, 3_000)
  end

  test "a memo of the desk is saved as it is typed (#199); another file waits for its save", %{dir: dir} do
    File.mkdir_p!(Path.join(dir, ".kiri/memo"))
    memo = Path.join(dir, ".kiri/memo/m.md")
    File.write!(memo, "")
    {view, _} = open([path: ".kiri/memo/m.md"], "erin")
    render_hook(view, "doc", %{})
    assert_reply(view, %{text: "", version: 0, writable: true})
    push(view, 0, [[0, "buy milk"]])
    assert_reply(view, %{ok: true})
    assert File.read!(memo) == "buy milk\n"
    # (The doc hears kiri's modified flag a moment later.)
    wait_until(fn -> not (render(view) =~ ~s(id="modified")) end, 3_000)

    {view, _} = open([path: "a.txt"], "erin")
    render_hook(view, "doc", %{})
    push(view, 0, [5, [0, "!"], 5])
    assert_reply(view, %{ok: true})
    assert File.read!(Path.join(dir, "a.txt")) == "alpha\nbeta\n"
  end

  test "the person's connection ends with the page", %{alice: alice} do
    {view, _} = open([path: "a.txt"], "dave")
    render_hook(view, "doc", %{})
    assert Enum.any?(agents(alice), &(&1["name"] == "dave"))
    GenServer.stop(view.pid)
    wait_until(fn -> not Enum.any?(agents(alice), &(&1["name"] == "dave")) end, 2_000)
  end

  test "who may write is the key's, never the address; a key taken back writes no more (#161)", %{alice: alice} do
    on_exit(fn -> for n <- ["hana", "taro"], do: KiriHub.Invites.revoke(n) end)
    {:ok, viewer} = KiriHub.Invites.create("hana", false)
    {:ok, writer} = KiriHub.Invites.create("taro", true)

    # Seeing only: from 127.0.0.1 like any page through ssh -L, and still read only.
    {view, _} = open([path: "a.txt"], "hana?", viewer)
    render_hook(view, "doc", %{})
    assert_reply(view, %{writable: false})
    push(view, 0, [5, [0, "!"], 5])
    assert_reply(view, %{ok: false, error: "read only"})
    render_hook(view, "save", %{})
    assert_reply(view, %{error: "read only"})
    refute Enum.any?(agents(alice), &(&1["role"] == "resident"))
    assert text(alice) == "alpha\nbeta"

    # The links carry the page's own key, never this machine's.
    html = render(view)
    assert html =~ viewer
    refute html =~ KiriHub.token()

    {:ok, _, window} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => viewer})
      |> live("/?t=#{viewer}")

    refute window =~ KiriHub.token()

    # Writing: by the key's name, whatever name the page gives.
    {view, _} = open([path: "a.txt"], "someone", writer)
    render_hook(view, "doc", %{})
    assert_reply(view, %{writable: true})
    assert Enum.any?(agents(alice), &(&1["name"] == "taro" and &1["role"] == "resident"))
    refute Enum.any?(agents(alice), &(&1["name"] == "someone"))
    push(view, 0, [5, [0, "!"], 5])
    assert_reply(view, %{ok: true})
    assert text(alice) == "alpha!\nbeta"

    # Taken back: the open page writes no more.
    :ok = KiriHub.Invites.revoke("taro")
    push(view, 1, [6, [0, "?"], 5])
    assert_reply(view, %{ok: false, error: "read only"})
    render_hook(view, "undo", %{})
    assert_reply(view, %{error: "read only: the key may no longer write"})
    assert text(alice) == "alpha!\nbeta"
  end

  test "kiri's fog switches by a click, and the deep fog's changed lines as marks", %{alice: alice} do
    {view, _} = open([path: "a.txt"], "erin")
    render_hook(view, "doc", %{})
    assert_reply(view, %{fog_lines: []})

    view |> element("#switch-fog") |> render_click()
    assert on?(alice, "fog")
    view |> element("#switch-fog") |> render_click()
    refute on?(alice, "fog")

    view |> element("#switch-deepfog") |> render_click()
    assert on?(alice, "deepfog")
    wait_until(fn -> render(view) =~ ~s(id="fogbadge") end, 3_000)

    # An agent's edit in the fog: its line comes to the page as a mark.
    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.txt", start: %{line: 1, col: 0}, end: %{line: 1, col: 4}, text: "BETA"})

    assert_push_event(view, "fogmarks", %{lines: [1]}, 5_000)

    # Clearing while a Claude Code session is at work takes a second click.
    me = String.to_integer(System.pid())
    {:ok, _} = Raw.call(alice, "agent_state", %{agent_pid: me, agent: "claude", session_id: "s1", state: "working"})
    session = KiriHub.Kiri.Session.via(Watcher.current())
    wait_until(fn -> Enum.any?(KiriHub.Kiri.Session.snapshot(session).agents, &(&1["state"] == "working")) end, 3_000)

    assert view |> element("#switch-deepfog") |> render_click() =~ "at work: click again to clear"
    assert on?(alice, "deepfog")
    view |> element("#switch-deepfog") |> render_click()
    refute on?(alice, "deepfog")
    assert_push_event(view, "fogmarks", %{lines: []}, 5_000)
  end

  test "a key that may only see cannot turn kiri's switches", %{alice: alice} do
    on_exit(fn -> KiriHub.Invites.revoke("hana") end)
    {:ok, viewer} = KiriHub.Invites.create("hana", false)
    {view, _} = open([path: "a.txt"], nil, viewer)
    assert render(view) =~ ~r/id="switch-fog"[^>]*disabled/
    render_click(view, "switch", %{"name" => "fog"})
    refute on?(alice, "fog")
  end

  test "opens at a line from the window, and says who else is at the file (#160)", %{alice: alice} do
    {view, html} = open([path: "a.txt", line: "2"], "erin")
    assert html =~ ~s(data-line="2")
    {_, html} = open(path: "a.txt", line: "x")
    refute html =~ "data-line"

    # alice reads the file: she is here; the page's own connection is not listed.
    {:ok, _} = Raw.call(alice, "get_text", %{path: "a.txt"})
    wait_until(fn -> render(view) =~ ~r{id="here".*alice}s end, 3_000)
    render_hook(view, "doc", %{})
    push(view, 0, [5, [0, "!"], 5])
    wait_until(fn -> Enum.any?(agents(alice), &(&1["name"] == "erin" and &1["file"])) end, 3_000)
    refute render(view) =~ ~r{id="here".*erin}s

    # At another file: gone from here.
    {:ok, _} = Raw.call(alice, "get_text", %{path: "sub/b.txt"})
    wait_until(fn -> not (render(view) =~ ~s(id="here")) end, 3_000)
  end

  test "only the files under kiri's directory" do
    {view, _} = open(path: "../elsewhere.txt")
    assert render(view) =~ "only the files under kiri"
  end
end
