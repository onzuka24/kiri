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
  with the page's key, which the document cannot know. So do its images
  (`image` decides, #179): one under kiri's directory comes from the
  hub's `/file`. An image of another site becomes a link to it (its alt
  text alone inside a link), so that the page fetches nothing from
  elsewhere and tells no other site it was read; a `data:` one stays.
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
  it; `image` the same for an image's source (nil keeps it, or makes it a
  link when it is on another site).
  """
  def parts(path, text, link \\ fn _ -> nil end, image \\ fn _ -> nil end) do
    if ext(path) in @mermaid do
      [{:mermaid, text}]
    else
      for part <- blocks(String.split(text, "\n")), part != {:markdown, ""} do
        case part do
          {:markdown, md} -> {:html, html(md, link, image)}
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

  # The links' and images' tags of MDEx's HTML, rewritten in one pass that
  # knows whether an image is inside a link (a link in a link is no HTML).
  @tags ~r/<a href="[^"]*"|<\/a>|<img src="[^"]*"[^>]*?\/>/

  defp html(md, link, image) do
    {out, _} =
      md
      |> MDEx.to_html!(@options)
      |> then(&Regex.split(@tags, &1, include_captures: true))
      |> Enum.map_reduce(0, &tag(&1, &2, link, image))

    IO.iodata_to_binary(out)
  end

  defp tag("</a>", depth, _, _), do: {"</a>", max(depth - 1, 0)}

  defp tag(~s(<a href=") <> _ = piece, depth, link, _) do
    case Regex.run(~r/^<a href="([^"]*)"$/, piece) do
      [_, href] -> {relink(piece, href, link), depth + 1}
      nil -> {piece, depth}
    end
  end

  defp tag(~s(<img src=") <> _ = piece, depth, _, image) do
    case Regex.run(~r/^<img src="([^"]*)"(.*)\/>$/s, piece) do
      [_, src, rest] -> {picture(piece, src, rest, depth, image), depth}
      nil -> {piece, depth}
    end
  end

  defp tag(text, depth, _, _), do: {text, depth}

  defp relink(whole, href, link) do
    case link.(unescape(href)) do
      nil -> whole
      to -> ~s(<a href=") <> escape(to) <> ~s(")
    end
  end

  defp picture(whole, src, rest, depth, image) do
    cond do
      String.starts_with?(src, "data:") ->
        whole

      elsewhere?(src) ->
        alt = with [_, a] when a != "" <- Regex.run(~r/ alt="([^"]*)"/, rest), do: a, else: (_ -> src)
        # The attributes' text is escaped already, as the text needs.
        if depth > 0, do: alt, else: ~s(<a href="#{src}" class="elsewhere">#{alt}</a>)

      to = image.(unescape(src)) ->
        ~s(<img src=") <> escape(to) <> ~s(") <> rest <> "/>"

      true ->
        whole
    end
  end

  # Another site's: with a scheme, or from `//`.
  defp elsewhere?(src), do: String.starts_with?(src, "//") or Regex.match?(~r/^[a-z][a-z0-9+.-]*:/i, src)

  defp unescape(attr), do: String.replace(attr, "&amp;", "&")
  defp escape(text), do: text |> Plug.HTML.html_escape() |> IO.iodata_to_binary()
end
