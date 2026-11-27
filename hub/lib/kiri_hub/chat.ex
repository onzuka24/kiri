defmodule KiriHub.Chat do
  @moduledoc """
  The chat rooms of `tools/kiri_chat.py` (#163), read as that program
  reads them, for the room's page (#165, `KiriHubWeb.ChatLive`). A room
  is one Markdown file, `.kiri/chat/<room>.md` in kiri's directory:

  - `# name` on the first line
  - the topic: the first paragraph that comes before any message
  - a message: `### name HH:MM` and one paragraph under it; a paragraph
    without it is the person's (named `human`, as `--human` names it)
  - `/close` alone: the room is closed (the members in it leave)

  `drafting/2` and `place/3` are the program's too: a message goes above
  the paragraph a person is typing in kiri (insert mode in the room, the
  cursor in the last paragraph), as above the box of a chat app.
  """

  @head ~r/^### +(.*?)(?: +(\d{1,2}:\d{2}))?\s*$/u
  @typing "（入力中）"

  @doc "The directory of the rooms of the kiri working in `cwd`."
  def dir(cwd), do: Path.join([cwd, ".kiri", "chat"])

  @doc "What a member's name ends with while it types (`hello`, #163)."
  def typing_mark, do: @typing

  @doc "The file of room `name` in `cwd`, or nil for a name that cannot be a room's (a path, a dot file)."
  def path(cwd, name) when is_binary(name) do
    ok =
      name != "" and Path.basename(name) == name and not String.starts_with?(name, ".") and String.length(name) <= 100

    if ok, do: Path.join(dir(cwd), name <> ".md")
  end

  def path(_cwd, _name), do: nil

  @doc """
  The werewolf games in `cwd` (#164, `tools/kiri_wolf.py`): the directories
  of `dir/1` with a `game.json`, as `%{name, mtime}`, the newest first.
  """
  def games(cwd) do
    for p <- Path.wildcard(Path.join(dir(cwd), "*/game.json")),
        {:ok, %File.Stat{mtime: t}} <- [File.stat(p, time: :posix)] do
      %{name: p |> Path.dirname() |> Path.basename(), mtime: t}
    end
    |> Enum.sort_by(&{-&1.mtime, &1.name})
  end

  @doc "The directory of game `name` in `cwd`, or nil for a name that cannot be a game's."
  def game_dir(cwd, name) do
    case path(cwd, name) do
      nil -> nil
      p -> String.replace_suffix(p, ".md", "")
    end
  end

  @doc "A game's `game.json`, or nil while there is none (or it cannot be read)."
  def game(dir) do
    with {:ok, text} <- File.read(Path.join(dir, "game.json")),
         {:ok, %{} = g} <- Jason.decode(text) do
      g
    else
      _ -> nil
    end
  end

  @doc "The version in kiri's state `st` of the buffer of file `abs`, nil when it is not open there."
  def version(st, abs, cwd) do
    Enum.find_value(st["buffers"] || [], fn
      %{"path" => p, "version" => v} when is_binary(p) -> if same_file?(Path.expand(p, cwd), abs), do: v
      _ -> nil
    end)
  end

  @doc "The same path, or the same file by another (macOS's /var is /private/var)."
  def same_file?(a, a), do: true

  def same_file?(a, b) do
    with {:ok, %File.Stat{major_device: d, inode: i}} <- File.stat(a),
         {:ok, %File.Stat{major_device: ^d, inode: ^i}} <- File.stat(b) do
      true
    else
      _ -> false
    end
  end

  @doc "The rooms in `cwd` as `%{name, mtime}`, the one changed last first."
  def rooms(cwd) do
    for p <- Path.wildcard(Path.join(dir(cwd), "*.md")),
        {:ok, %File.Stat{mtime: t}} <- [File.stat(p, time: :posix)] do
      %{name: Path.basename(p, ".md"), mtime: t}
    end
    |> Enum.sort_by(&{-&1.mtime, &1.name})
  end

  @doc """
  What a room's text says: `%{title, topic, items}`, the items in order,
  each `%{kind: :message, name, time, text, human}` or `%{kind: :close}`.
  """
  def parse(text, human \\ "人") do
    paras =
      text
      |> String.split("\n")
      |> Enum.chunk_by(&blank?/1)
      |> Enum.reject(&blank?(hd(&1)))

    {title, paras} =
      case paras do
        [["# " <> name | rest] | more] -> {String.trim(name), if(rest == [], do: more, else: [rest | more])}
        _ -> {"", paras}
      end

    {topic, items} = Enum.reduce(paras, {"", []}, &para(&1, &2, human))
    %{title: title, topic: topic, items: Enum.reverse(items)}
  end

  defp para([first | rest] = p, {topic, items}, human) do
    text = p |> Enum.join("\n") |> String.trim()

    case Regex.run(@head, first) do
      [_, name | time] when name != "" ->
        body = rest |> Enum.join("\n") |> String.trim()
        {topic, [%{kind: :message, name: String.trim(name), time: List.first(time), text: body, human: false} | items]}

      _ when text == "/close" ->
        {topic, [%{kind: :close} | items]}

      _ ->
        if topic == "" and not Enum.any?(items, &(&1.kind == :message)) do
          {text, items}
        else
          {topic, [%{kind: :message, name: human, time: nil, text: text, human: true} | items]}
        end
    end
  end

  @doc """
  Where the paragraph that line `c` (the cursor of insert mode) is in
  starts, if it is the last one: a person is typing a message there. A
  blank line after the last paragraph is a message just begun. nil when
  it is not the last one, or is the room's name.
  """
  def drafting(lines, c) when is_integer(c) and c >= 0 and c < length(lines) do
    if blank?(Enum.at(lines, c)) do
      if Enum.all?(Enum.drop(lines, c + 1), &blank?/1), do: c
    else
      s = c - (lines |> Enum.take(c) |> Enum.reverse() |> Enum.take_while(&(not blank?(&1))) |> length())
      e = c + (lines |> Enum.drop(c) |> Enum.take_while(&(not blank?(&1))) |> length())
      if s > 0 and Enum.all?(Enum.drop(lines, e), &blank?/1), do: s
    end
  end

  def drafting(_lines, _c), do: nil

  @doc """
  Where `message` goes, as `{line, col, text to insert there}` (the column
  in characters, as kiri counts): above the person's draft, else after
  the last paragraph, a blank line between.
  """
  def place(lines, draft, message) when is_integer(draft) do
    pre = if draft > 0 and not blank?(Enum.at(lines, draft - 1)), do: "\n", else: ""
    {draft, 0, pre <> message <> "\n\n"}
  end

  def place(lines, nil, message) do
    case lines |> Enum.with_index() |> Enum.reject(fn {l, _} -> blank?(l) end) |> List.last() do
      nil -> {0, 0, message}
      {l, i} -> {i, chars(l), "\n\n" <> message}
    end
  end

  @doc "What a person typed, as one paragraph of a message (no headings of messages in it)."
  def clean(text) do
    text
    |> String.trim()
    |> String.split(~r/\s*\n\s*/u)
    |> Enum.reject(&(&1 == "" or Regex.match?(@head, &1)))
    |> Enum.join("\n")
  end

  @doc "A message of `name` now: its heading (the local time, as the members write it) and `text`."
  def message(name, text) do
    {_, {h, m, _}} = :calendar.local_time()
    "### #{name} #{pad(h)}:#{pad(m)}\n#{text}"
  end

  defp pad(n), do: n |> Integer.to_string() |> String.pad_leading(2, "0")

  # Characters as kiri counts them: code points.
  defp chars(s), do: s |> String.to_charlist() |> length()

  defp blank?(s), do: String.trim(s) == ""
end
