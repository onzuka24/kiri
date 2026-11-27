defmodule KiriHub.ChatTest do
  use ExUnit.Case, async: true

  alias KiriHub.Chat

  @room """
  # 雑談

  タブか空白か

  ### アキ 14:03
  タブです。
  理由は二つ。

  私は空白。

  ### ケン 14:04
  根拠は？

  /close

  ### ソラ
  霧の朝に。
  """

  test "a room as tools/kiri_chat.py reads it" do
    room = Chat.parse(@room)
    assert room.title == "雑談"
    assert room.topic == "タブか空白か"

    assert [
             %{kind: :message, name: "アキ", time: "14:03", text: "タブです。\n理由は二つ。", human: false},
             %{kind: :message, name: "人", time: nil, text: "私は空白。", human: true},
             %{kind: :message, name: "ケン", time: "14:04", text: "根拠は？"},
             %{kind: :close},
             %{kind: :message, name: "ソラ", time: nil, text: "霧の朝に。"}
           ] = room.items
  end

  test "the topic is the first paragraph before any message, and the name may run into it" do
    assert %{title: "r", topic: "お題", items: []} = Chat.parse("# r\nお題\n")
    assert %{title: "", topic: "", items: [%{name: "a"}, %{name: "人", text: "x"}]} = Chat.parse("### a 1:00\nhi\n\nx")
    assert %{title: "", topic: "", items: []} = Chat.parse("")
  end

  test "the paragraph a person is typing: the last one, or a blank line after it" do
    lines = ["# r", "", "### a 1:00", "hi", "", "draft", "more", ""]
    assert Chat.drafting(lines, 5) == 5
    assert Chat.drafting(lines, 6) == 5
    assert Chat.drafting(lines, 7) == 7
    assert Chat.drafting(lines, 3) == nil
    assert Chat.drafting(["# r"], 0) == nil
    assert Chat.drafting(lines, 99) == nil
  end

  test "where a message goes" do
    msg = "### b 1:01\nyo"
    # After the last paragraph, its column in characters as kiri counts them.
    assert Chat.place(["# r", "", "### a 1:00", "日本語", ""], nil, msg) == {3, 3, "\n\n" <> msg}
    # Above a draft, a blank line before it when there is none.
    assert Chat.place(["# r", "", "draft"], 2, msg) == {2, 0, msg <> "\n\n"}
    assert Chat.place(["# r", "hi", ""], 2, msg) == {2, 0, "\n" <> msg <> "\n\n"}
    assert Chat.place([""], nil, msg) == {0, 0, msg}
  end

  test "what a person typed, as one paragraph" do
    assert Chat.clean("  a\n\n\n b \n") == "a\nb"
    assert Chat.clean("### x 1:00\nhi") == "hi"
    assert Chat.clean("/close") == "/close"
    assert Chat.message("me", "hi") =~ ~r/^### me \d\d:\d\d\nhi$/
  end

  test "a room's file: a plain name only" do
    assert Chat.path("/w", "雑談") == "/w/.kiri/chat/雑談.md"
    for bad <- ["", "../x", "a/b", ".hidden", nil], do: assert(Chat.path("/w", bad) == nil)
  end

  test "the rooms, the one changed last first" do
    dir = Path.join(System.tmp_dir!(), "kchat-#{System.unique_integer([:positive])}")
    on_exit(fn -> File.rm_rf(dir) end)
    File.mkdir_p!(Chat.dir(dir))
    File.write!(Path.join(Chat.dir(dir), "old.md"), "# old")
    File.write!(Path.join(Chat.dir(dir), "new.md"), "# new")
    File.touch!(Path.join(Chat.dir(dir), "old.md"), System.os_time(:second) - 100)
    File.write!(Path.join(Chat.dir(dir), "notes.txt"), "")
    assert Enum.map(Chat.rooms(dir), & &1.name) == ["new", "old"]
  end
end
