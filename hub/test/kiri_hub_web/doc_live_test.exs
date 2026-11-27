defmodule KiriHubWeb.DocLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint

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
end
