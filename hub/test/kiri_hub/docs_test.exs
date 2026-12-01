defmodule KiriHub.DocsTest do
  use ExUnit.Case, async: true

  alias KiriHub.Docs

  test "which files are documents" do
    assert Docs.doc?("README.md")
    assert Docs.doc?("docs/a.MARKDOWN")
    assert Docs.doc?("flow.mmd")
    refute Docs.doc?("src/main.rs")
  end

  test "Markdown as HTML, Mermaid blocks in their places" do
    md = "# Title\n\ntext\n\n```mermaid\ngraph TD\n  A-->B\n```\n\nafter\n\n```rust\nlet x = 1;\n```\n"

    assert [{:html, head}, {:mermaid, "graph TD\n  A-->B"}, {:html, tail}] = Docs.parts("a.md", md)
    # Headings have ids, for the links to a part of a document.
    assert head =~ ~r/<h1 id="title">Title/

    assert tail =~ "<p>after</p>"
    # Other code blocks stay code.
    assert tail =~ ~s(<code class="language-rust">)
    # A whole .mmd file is its diagram.
    assert Docs.parts("f.mmd", "graph LR\n  X-->Y") == [{:mermaid, "graph LR\n  X-->Y"}]
    # An unclosed block is still a diagram; a ```mermaid inside another block is only text.
    assert [_, {:mermaid, "graph TD"}] = Docs.parts("a.md", "x\n\n```mermaid\ngraph TD")
    assert [{:html, html}] = Docs.parts("a.md", "````\n```mermaid\nA\n```\n````\n")
    assert html =~ "```mermaid"
  end

  test "no raw HTML, no unsafe links" do
    [{:html, html}] = Docs.parts("a.md", "<script>alert(1)</script>\n\n[x](javascript:alert(1)) <b>b</b>\n")
    refute html =~ "<script"
    refute html =~ "<b>"
    refute html =~ "javascript:"
  end

  test "links go where `link` says, others stay" do
    link = fn
      "docs/b.md#s" -> "/doc?path=docs/b.md&t=k#s"
      _ -> nil
    end

    [{:html, html}] = Docs.parts("a.md", "[b](docs/b.md#s) [w](https://example.com)\n", link)
    assert html =~ ~s(<a href="/doc?path=docs/b.md&amp;t=k#s">b</a>)
    assert html =~ ~s(<a href="https://example.com">w</a>)
  end

  test "images come where `image` says; another site's become links, data: ones stay" do
    image = fn
      "p.png" -> "/file?t=k&path=p.png"
      _ -> nil
    end

    md = """
    ![P](p.png "t") ![o](../o.png) ![e](https://e.com/e.png) ![](//e.com/n.png)
    [![in](https://e.com/in.png)](https://e.com) ![d](data:image/png;base64,AA)
    """

    [{:html, html}] = Docs.parts("a.md", md, fn _ -> nil end, image)
    assert html =~ ~s(<img src="/file?t=k&amp;path=p.png" alt="P" title="t" />)
    assert html =~ ~s(<img src="../o.png" alt="o" />)
    assert html =~ ~s(<a href="https://e.com/e.png" class="elsewhere">e</a>)
    assert html =~ ~s(<a href="//e.com/n.png" class="elsewhere">//e.com/n.png</a>)
    # Inside a link, the alt text alone (no link in a link).
    assert html =~ ~s(<a href="https://e.com">in</a>)
    assert html =~ ~s(<img src="data:image/png;base64,AA" alt="d" />)
    refute html =~ "e.com/e.png\" alt"
  end
end
