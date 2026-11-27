defmodule KiriHub.Doc.Text do
  @moduledoc """
  Text and changes between the browser's editor and kiri (#158).

  CodeMirror counts positions in UTF-16 code units over the whole
  document; kiri takes `{line, col}`, with `col` in Unicode scalar values.
  A change set is CodeMirror's JSON form of one (`ChangeSet.toJSON`): a
  list whose numbers keep that many units, `[n]` deletes n units, and
  `[n, line, ...]` puts the lines (joined by newlines) in place of n units.
  It covers the whole document. The text is kiri's: lines joined by `\\n`,
  with no newline after the last one.
  """

  @doc "The length of `text` in UTF-16 code units."
  def len16(text), do: count16(text, 0)

  defp count16(<<c::utf8, rest::binary>>, n) when c > 0xFFFF, do: count16(rest, n + 2)
  defp count16(<<_::utf8, rest::binary>>, n), do: count16(rest, n + 1)
  defp count16(<<>>, n), do: n

  @doc "`text` split after `n` UTF-16 code units: `{:ok, head, tail}`, or `:error` (too short, or within a pair)."
  def split16(text, n) when is_integer(n) and n >= 0 do
    with {:ok, bytes} <- at16(text, n, 0) do
      {:ok, binary_part(text, 0, bytes), binary_part(text, bytes, byte_size(text) - bytes)}
    end
  end

  def split16(_, _), do: :error

  defp at16(_text, 0, b), do: {:ok, b}

  defp at16(text, n, b) do
    case text do
      <<_::binary-size(^b), c::utf8, _::binary>> ->
        w = if c > 0xFFFF, do: 2, else: 1
        if w > n, do: :error, else: at16(text, n - w, b + byte_size(<<c::utf8>>))

      _ ->
        :error
    end
  end

  @doc "`text` with the change set applied: `{:ok, text}` or `:error`."
  def apply(text, changes) do
    with {:ok, parts} <- parts(text, changes) do
      {:ok, parts |> Enum.map(&put/1) |> IO.iodata_to_binary()}
    end
  end

  @doc """
  The change set as kiri's `edits`: `{:ok, edits}`, each
  `%{start: %{line, col}, end: %{line, col}, text}` in the text before it,
  as kiri takes them; or `:error`.
  """
  def edits(text, changes) do
    with {:ok, parts} <- parts(text, changes) do
      {edits, _} =
        Enum.reduce(parts, {[], {0, 0}}, fn
          {:keep, k}, {acc, at} ->
            {acc, advance(at, k)}

          {:put, "", ""}, {acc, at} ->
            {acc, at}

          {:put, gone, put}, {acc, at} ->
            to = advance(at, gone)
            {[%{start: pos(at), end: pos(to), text: put} | acc], to}
        end)

      {:ok, Enum.reverse(edits)}
    end
  end

  defp put({:keep, k}), do: k
  defp put({:put, _, put}), do: put

  defp pos({line, col}), do: %{line: line, col: col}

  defp advance({line, col}, bin) do
    case :binary.split(bin, "\n", [:global]) do
      [one] -> {line, col + scalars(one)}
      parts -> {line + length(parts) - 1, scalars(List.last(parts))}
    end
  end

  defp scalars(bin), do: length(:unicode.characters_to_list(bin))

  defp parts(text, changes) when is_list(changes), do: parts(text, changes, [])
  defp parts(_, _), do: :error

  defp parts("", [], acc), do: {:ok, Enum.reverse(acc)}
  defp parts(_, [], _), do: :error

  defp parts(rest, [n | more], acc) when is_integer(n) do
    with {:ok, kept, rest} <- split16(rest, n), do: parts(rest, more, [{:keep, kept} | acc])
  end

  defp parts(rest, [[n | lines] | more], acc) when is_integer(n) do
    if Enum.all?(lines, &is_binary/1) do
      with {:ok, gone, rest} <- split16(rest, n), do: parts(rest, more, [{:put, gone, Enum.join(lines, "\n")} | acc])
    else
      :error
    end
  end

  defp parts(_, _, _), do: :error

  @doc """
  The lines (from 0) of the new text that a unified diff changes: those it
  adds, and where it took lines away (the line now in their place). For
  the deep fog's marks (#159).
  """
  def changed_lines(diff) do
    diff
    |> String.split("\n")
    |> Enum.reduce({nil, MapSet.new()}, fn line, {at, marks} ->
      case {line, at} do
        {"@@" <> _, _} -> {hunk_start(line), marks}
        {_, nil} -> {nil, marks}
        {"+" <> _, n} -> {n + 1, MapSet.put(marks, n)}
        {"-" <> _, n} -> {n, MapSet.put(marks, max(n, 0))}
        {" " <> _, n} -> {n + 1, marks}
        {_, n} -> {n, marks}
      end
    end)
    |> elem(1)
    |> Enum.sort()
  end

  defp hunk_start(line) do
    case Regex.run(~r/^@@ -\d+(?:,\d+)? \+(\d+)/, line) do
      [_, n] -> String.to_integer(n) - 1
      _ -> nil
    end
  end

  @doc """
  A change set from `a` to `b` (nil when they are the same): the common
  head and tail kept, what is between replaced. When one place changed,
  as kiri's changes mostly are, that is exactly it.
  """
  def diff(a, a), do: nil

  def diff(a, b) do
    p = prefix(a, b)
    s = suffix(a, b, p)
    mid_a = binary_part(a, p, byte_size(a) - p - s)
    mid_b = binary_part(b, p, byte_size(b) - p - s)
    put = if mid_b == "", do: [len16(mid_a)], else: [len16(mid_a) | String.split(mid_b, "\n")]

    [len16(binary_part(a, 0, p)), put, len16(binary_part(a, byte_size(a) - s, s))]
    |> Enum.reject(&(&1 == 0))
  end

  # The common head, ending where a character starts in both.
  defp prefix(a, b), do: back(a, b, :binary.longest_common_prefix([a, b]))

  defp back(a, b, p) when p > 0 do
    if inside?(a, p) or inside?(b, p), do: back(a, b, p - 1), else: p
  end

  defp back(_, _, p), do: p

  # The common tail, not reaching into the head, starting where a character starts.
  defp suffix(a, b, p) do
    s = min(:binary.longest_common_suffix([a, b]), min(byte_size(a), byte_size(b)) - p)
    forth(a, s)
  end

  defp forth(a, s) when s > 0 do
    if inside?(a, byte_size(a) - s), do: forth(a, s - 1), else: s
  end

  defp forth(_, s), do: s

  # Whether byte `i` of `bin` continues a character (UTF-8: 0b10xxxxxx).
  defp inside?(bin, i) when i < byte_size(bin), do: Bitwise.band(:binary.at(bin, i), 0xC0) == 0x80
  defp inside?(_, _), do: false
end
