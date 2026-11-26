defmodule KiriHub.View.Diff do
  @moduledoc """
  Lines compared (#149), as `tools/kiri_view.py` did with `difflib`: when
  each line last changed (`heat/4`), the unified diff since the last save
  (`unified/3`), and the Mermaid sources of a file (`diagrams/2`).

  Only what lies between the common head and tail of the two texts is
  diffed (`List.myers_difference/2`); a middle of more than a million
  line pairs counts as all changed, so a big rewrite costs nothing more.
  """

  @context 3
  @max 200_000
  @cells 1_000_000

  @doc "The lengths of the common head and tail of two lists of lines."
  def trim(a, b) do
    p = head(a, b, 0)
    {p, head(Enum.reverse(Enum.drop(a, p)), Enum.reverse(Enum.drop(b, p)), 0)}
  end

  defp head([x | a], [x | b], n), do: head(a, b, n + 1)
  defp head(_, _, n), do: n

  # What turns `a` into `b`: [eq: lines, del: lines, ins: lines].
  defp script([], []), do: []
  defp script([], b), do: [ins: b]
  defp script(a, []), do: [del: a]

  defp script(a, b) do
    if length(a) * length(b) > @cells, do: [del: a, ins: b], else: List.myers_difference(a, b)
  end

  defp middle(list, p, s), do: list |> Enum.drop(p) |> Enum.take(length(list) - p - s)

  @doc """
  The buffer went from `old` to `new` lines; `heat` held when each old line
  last changed. Unchanged lines keep their time, changed ones get `now`, and
  where lines went away the line now there gets `now` too.
  """
  def heat(old, heat, new, now) do
    {p, s} = trim(old, new)
    {mid, marks} = mid_heat(script(middle(old, p, s), middle(new, p, s)), Enum.drop(heat, p), p, now)
    heat = Enum.take(heat, p) ++ mid ++ Enum.take(heat, -s)
    n = length(new)

    marks
    |> Enum.filter(fn _ -> n > 0 end)
    |> Enum.reduce(heat, fn m, h -> List.replace_at(h, min(m, n - 1), now) end)
  end

  defp mid_heat(ops, old_heat, at, now) do
    {rev, _, _, marks} =
      Enum.reduce(ops, {[], old_heat, at, []}, fn
        {:eq, lines}, {out, h, j, marks} ->
          n = length(lines)
          {Enum.reverse(Enum.take(h, n), out), Enum.drop(h, n), j + n, marks}

        {:del, lines}, {out, h, j, marks} ->
          {out, Enum.drop(h, length(lines)), j, [j | marks]}

        {:ins, lines}, {out, h, j, marks} ->
          n = length(lines)
          {List.duplicate(now, n) ++ out, h, j + n, marks}
      end)

    {Enum.reverse(rev), marks}
  end

  @doc """
  The unified diff of `a` to `b` (lists of lines) under the name `name`, as
  `diff -u` writes it ("" when they are the same), cut at 200,000 characters.
  """
  def unified(name, a, b) do
    {p, s} = trim(a, b)

    if p == length(a) and p == length(b) do
      ""
    else
      lo = max(p - @context, 0)
      tail = min(s, @context)

      ops =
        for(line <- a |> Enum.drop(lo) |> Enum.take(p - lo), do: {:eq, line}) ++
          Enum.flat_map(script(middle(a, p, s), middle(b, p, s)), fn {tag, lines} -> Enum.map(lines, &{tag, &1}) end) ++
          for line <- Enum.take(a, -s) |> Enum.take(tail), do: {:eq, line}

      text = Enum.join(["--- a/#{name}", "+++ b/#{name}" | hunks(ops, lo)], "\n")
      cut(text)
    end
  end

  defp cut(text) when byte_size(text) <= @max, do: text

  defp cut(text) do
    case String.length(text) - @max do
      more when more > 0 -> String.slice(text, 0, @max) <> "\n… (#{more} more characters)"
      _ -> text
    end
  end

  # The hunks of an edit script, with 3 lines of context, joined when no
  # more than 6 unchanged lines lie between two changes (as difflib does).
  defp hunks(ops, lo) do
    ops = List.to_tuple(ops)
    n = tuple_size(ops)

    # Where each op stands in a and in b.
    {places, _} =
      Enum.map_reduce(0..(n - 1)//1, {0, 0}, fn i, {ia, ib} ->
        case elem(ops, i) do
          {:eq, _} -> {{ia, ib}, {ia + 1, ib + 1}}
          {:del, _} -> {{ia, ib}, {ia + 1, ib}}
          {:ins, _} -> {{ia, ib}, {ia, ib + 1}}
        end
      end)

    places = List.to_tuple(places)

    0..(n - 1)//1
    |> Enum.reject(&match?({:eq, _}, elem(ops, &1)))
    |> Enum.chunk_while(
      nil,
      fn
        i, nil -> {:cont, {i, i}}
        i, {first, last} when i - last - 1 <= 2 * @context -> {:cont, {first, i}}
        i, group -> {:cont, group, {i, i}}
      end,
      fn
        nil -> {:cont, nil}
        group -> {:cont, group, nil}
      end
    )
    |> Enum.flat_map(fn {first, last} ->
      from = max(first - @context, 0)
      to = min(last + @context, n - 1)
      lines = for i <- from..to, do: elem(ops, i)
      {ia, ib} = elem(places, from)
      ac = Enum.count(lines, &(elem(&1, 0) != :ins))
      bc = Enum.count(lines, &(elem(&1, 0) != :del))
      header = "@@ -#{range(ia + lo, ac)} +#{range(ib + lo, bc)} @@"

      [
        header
        | Enum.map(lines, fn
            {:eq, l} -> " " <> l
            {:del, l} -> "-" <> l
            {:ins, l} -> "+" <> l
          end)
      ]
    end)
  end

  defp range(start, 1), do: "#{start + 1}"
  defp range(start, 0), do: "#{start},0"
  defp range(start, count), do: "#{start + 1},#{count}"

  @fence ~r/^ {0,3}(`{3,}|~{3,})\s*(\S*)/

  @doc "The Mermaid sources of a file: its ```mermaid blocks, or the whole of a `.mmd` file."
  def diagrams(path, lines) do
    case path |> Path.extname() |> String.downcase() do
      ext when ext in [".mmd", ".mermaid"] ->
        text = lines |> Enum.join("\n") |> String.trim()
        if text == "", do: [], else: [text]

      ext when ext in [".md", ".markdown"] ->
        blocks(lines)

      _ ->
        []
    end
  end

  defp blocks(lines) do
    {out, _, _} =
      Enum.reduce(lines, {[], nil, nil}, fn line, {out, fence, body} ->
        m = Regex.run(@fence, line)

        cond do
          fence == nil and m != nil ->
            [_, f, info] = m
            {out, f, if(String.downcase(info) == "mermaid", do: [], else: nil)}

          fence == nil ->
            {out, nil, nil}

          m != nil and closes?(m, fence) ->
            text = if body, do: body |> Enum.reverse() |> Enum.join("\n"), else: ""
            {if(String.trim(text) != "", do: [text | out], else: out), nil, nil}

          body != nil ->
            {out, fence, [line | body]}

          true ->
            {out, fence, body}
        end
      end)

    Enum.reverse(out)
  end

  defp closes?([_, f, info], fence),
    do: info == "" and String.first(f) == String.first(fence) and byte_size(f) >= byte_size(fence)
end
