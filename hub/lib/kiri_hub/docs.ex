defmodule KiriHub.Docs do
  @moduledoc """
  The documents' page (#172): Markdown made into HTML by MDEx (comrak),
  which leaves no raw HTML (`<!-- raw HTML omitted -->` in its place) and
  no unsafe links (`javascript:` and the like come out empty). The
  ```` ```mermaid ```` blocks of a Markdown file, and a whole `.mmd` file,
  come out as diagrams for the page to draw with mermaid.js (strict), each
  in its place between the Markdown around it.

  Links in a document go to the hub's pages instead (`link` decides): a
  file under kiri's directory opens in the documents' page or the editor,
  with the page's key, which the document cannot know.
  """

  @markdown ~w(.md .markdown)
  @mermaid ~w(.mmd .mermaid)
  @fence ~r/^ {0,3}(`{3,}|~{3,})\s*(\S*)/
  @options [
    extension: [table: true, strikethrough: true, tasklist: true, autolink: true, footnotes: true, header_id_prefix: ""],
    render: [unsafe: false]
  ]

  @doc "Whether the documents' page shows `path` (Markdown or Mermaid)."
  def doc?(path), do: ext(path) in (@markdown ++ @mermaid)

  @doc """
  `text` of the file `path` as the page's parts, in order: `{:html, html}`
  (safe to put in the page as it is) and `{:mermaid, source}`. `link`
  takes a link's target and answers the one to put instead, or nil to keep
  it.
  """
  def parts(path, text, link \\ fn _ -> nil end) do
    if ext(path) in @mermaid do
      [{:mermaid, text}]
    else
      for part <- blocks(String.split(text, "\n")), part != {:markdown, ""} do
        case part do
          {:markdown, md} -> {:html, html(md, link)}
          diagram -> diagram
        end
      end
    end
  end

  defp ext(path), do: path |> Path.extname() |> String.downcase()

  # The Markdown between the Mermaid blocks, and those blocks. Other code
  # blocks stay in the Markdown (a ```mermaid inside one is only text).
  defp blocks(lines) do
    {parts, md, fence} = Enum.reduce(lines, {[], [], nil}, &step/2)

    parts =
      case fence do
        {:mermaid, _, src} -> [{:mermaid, join(src)} | parts]
        _ -> parts
      end

    Enum.reverse([{:markdown, join(md)} | parts])
  end

  defp step(line, {parts, md, nil}) do
    case Regex.run(@fence, line) do
      [_, f, "mermaid"] -> {[{:markdown, join(md)} | parts], [], {:mermaid, f, []}}
      [_, f, _] -> {parts, [line | md], {:code, f}}
      nil -> {parts, [line | md], nil}
    end
  end

  defp step(line, {parts, md, {:code, f}}), do: {parts, [line | md], if(closes?(line, f), do: nil, else: {:code, f})}

  defp step(line, {parts, md, {:mermaid, f, src}}) do
    if closes?(line, f),
      do: {[{:mermaid, join(src)} | parts], md, nil},
      else: {parts, md, {:mermaid, f, [line | src]}}
  end

  # A closing fence: the same character, at least as many, nothing else.
  defp closes?(line, f) do
    t = String.trim(line)
    c = binary_part(f, 0, 1)
    byte_size(t) >= byte_size(f) and t == String.duplicate(c, byte_size(t))
  end

  defp join(reversed), do: reversed |> Enum.reverse() |> Enum.join("\n")

  defp html(md, link) do
    md
    |> MDEx.to_html!(@options)
    |> then(&Regex.replace(~r/<a href="([^"]*)"/, &1, fn whole, href -> relink(whole, href, link) end))
  end

  defp relink(whole, href, link) do
    case link.(String.replace(href, "&amp;", "&")) do
      nil -> whole
      to -> ~s(<a href=") <> (to |> Plug.HTML.html_escape() |> IO.iodata_to_binary()) <> ~s(")
    end
  end
end
