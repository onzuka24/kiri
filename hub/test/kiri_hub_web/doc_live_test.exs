defmodule KiriHubWeb.DocLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Plug.Conn, only: [get_resp_header: 2]
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.{Finder, Watcher}
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint

  @png <<0x89, "PNG\r\n", 0x1A, "\n", 0::64>>

  setup do
    dir = tmp_dir!()
    File.mkdir_p!(Path.join(dir, "docs"))

    File.write!(Path.join(dir, "a.md"), """
    # Guide

    See [b](docs/b.md#more), [code](src/x.rs) and [out](../x.md).

    ```mermaid
    graph TD
      A-->B
    ```

    <script>alert(1)</script>
    """)

    File.write!(Path.join(dir, "docs/b.md"), "# B\n\n## More\n")

    File.write!(Path.join(dir, "docs/pics.md"), """
    ![p](../img/a%20p.png) ![e](https://example.com/e.png) ![o](../../o.png)
    """)

    File.mkdir_p!(Path.join(dir, "img"))
    File.write!(Path.join(dir, "img/a p.png"), @png)

    File.write!(
      Path.join(dir, "img/s.svg"),
      ~s(<?xml version="1.0"?>\n<!-- x -->\n<svg xmlns="http://www.w3.org/2000/svg"/>)
    )

    File.write!(Path.join(dir, "img/fake.png"), "not an image\n")
    File.write!(Path.join(dir, "img/big.png"), @png <> :binary.copy(<<0>>, 10 * 1024 * 1024))
    secret = Path.join(tmp_dir!(), "secret.png")
    File.write!(secret, @png)
    File.ln_s!(secret, Path.join(dir, "img/link.png"))
    File.write!(Path.join(dir, "flow.mmd"), "graph LR\n  X-->Y\n")
    File.write!(Path.join(dir, "notes.txt"), "not a document\n")
    System.cmd("git", ["init", "-q"], cd: dir)
    System.cmd("git", ["add", "."], cd: dir)
    kiri = start_kiri(dir, "k.sock", "notes.txt")
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "alice"})
    {:ok, dir: dir, alice: alice}
  end

  defp open(query) do
    {:ok, view, _} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => KiriHub.token()})
      |> live("/doc?" <> URI.encode_query([t: KiriHub.token()] ++ query))

    view
  end

  test "lists the documents only" do
    html = render(open([]))
    assert html =~ ~s(path=a.md")
    assert html =~ ~s(path=docs%2Fb.md")
    assert html =~ ~s(path=flow.mmd")
    refute html =~ "notes.txt"
    assert html =~ ~s(<b class="here">docs</b>)
  end

  test "the tab's title: kiri's project, then the page or the file open (#249)", %{dir: dir} do
    project = Path.basename(Finder.real(dir))
    assert page_title(open([])) == project <> " · docs"
    assert page_title(open(path: "docs/b.md")) == project <> " · b.md"

    html = build_conn() |> Map.put(:host, "127.0.0.1") |> get("/doc?t=#{KiriHub.token()}") |> html_response(200)
    assert html =~ ~s(<title data-default="kiri hub">#{project} · docs</title>)
  end

  test "Markdown as HTML with its diagrams, links to the hub's pages, no raw HTML" do
    view = open(path: "a.md")
    html = render(view)
    assert html =~ ~r/<h1 id="guide">Guide/
    assert html =~ ~s(phx-hook="Mermaid")
    assert html =~ ~s(data-src="graph TD\n  A--&gt;B")
    refute html =~ "<script>alert"
    t = KiriHub.token()
    # Another document opens here, any other file under kiri's directory in the editor.
    assert html =~ ~s(<a href="/doc?t=#{t}&amp;path=docs%2Fb.md#more">b</a>)
    assert html =~ ~s(<a href="/edit?t=#{t}&amp;path=src%2Fx.rs">code</a>)
    # Outside it, the link stays as the document has it.
    assert html =~ ~s(<a href="../x.md">out</a>)
  end

  test "a .mmd file is its diagram" do
    assert render(open(path: "flow.mmd")) =~ ~s(data-src="graph LR\n  X--&gt;Y")
  end

  test "it follows the buffer, unsaved changes included", %{alice: alice} do
    view = open(path: "a.md")
    assert render(view) =~ ~r/<h1 id="guide">Guide/

    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.md", start: %{line: 0, col: 2}, end: %{line: 0, col: 7}, text: "Manual"})

    wait_until(fn -> render(view) =~ ~r/<h1 id="manual">Manual/ end, 5_000)
  end

  test "only the files under kiri's directory" do
    assert render(open(path: "../elsewhere.md")) =~ "only the files under kiri"
  end

  test "images under kiri's directory come from /file, another site's are links" do
    html = render(open(path: "docs/pics.md"))
    assert html =~ ~s(<img src="/file?t=#{KiriHub.token()}&amp;path=img%2Fa+p.png" alt="p")
    assert html =~ ~s(<a href="https://example.com/e.png" class="elsewhere">e</a>)
    # Outside it, as the document has it (the page's CSP loads nothing from there).
    assert html =~ ~s(<img src="../../o.png" alt="o")
  end

  defp file(query, token \\ KiriHub.token()) do
    build_conn() |> Map.put(:host, "127.0.0.1") |> get("/file?" <> URI.encode_query([t: token] ++ query))
  end

  test "/file: the images under kiri's directory, by their first bytes" do
    conn = file(path: "img/a p.png")
    assert response(conn, 200) == @png
    assert get_resp_header(conn, "content-type") == ["image/png"]
    assert get_resp_header(conn, "x-content-type-options") == ["nosniff"]
    assert get_resp_header(conn, "cache-control") == ["no-store"]

    # An SVG's scripts do not run, even when it is opened by itself.
    conn = file(path: "img/s.svg")
    assert response(conn, 200) =~ "<svg"
    assert get_resp_header(conn, "content-type") == ["image/svg+xml"]
    [csp] = get_resp_header(conn, "content-security-policy")
    assert csp =~ "default-src 'none'"
    assert csp =~ "sandbox"
  end

  test "/file refuses: no key, outside kiri's directory, not an image, too large" do
    assert file([path: "img/a p.png"], "wrong") |> response(403) =~ "token"
    assert build_conn() |> Map.put(:host, "127.0.0.1") |> get("/file?path=img/a.png") |> response(403)
    assert file(path: "../a.md") |> response(403) =~ "only the files under kiri"
    assert file(path: "/etc/hosts") |> response(403) =~ "only the files under kiri"
    # A symbolic link to a file outside it.
    assert file(path: "img/link.png") |> response(403) =~ "only the files under kiri"
    # The name says PNG, the bytes do not.
    assert file(path: "img/fake.png") |> response(415) =~ "not an image"
    assert file(path: "a.md") |> response(415)
    assert file(path: "img/big.png") |> response(413)
    assert file(path: "img/none.png") |> response(404)
    assert file(path: "img") |> response(404)
    assert file([]) |> response(400)
  end
end
