defmodule KiriHub.Doc.TextTest do
  use ExUnit.Case, async: true

  alias KiriHub.Doc.Text

  test "UTF-16 lengths and splits" do
    assert Text.len16("aあ😀") == 4
    assert Text.split16("a😀b", 3) == {:ok, "a😀", "b"}
    assert Text.split16("a😀b", 2) == :error
    assert Text.split16("ab", 3) == :error
  end

  test "a change set applied, and as kiri's edits" do
    assert Text.apply("alpha\nbeta", [6, [4, "BETA"]]) == {:ok, "alpha\nBETA"}
    assert Text.apply("alpha\nbeta", [5, [0, "", "x"], 5]) == {:ok, "alpha\nx\nbeta"}
    assert Text.apply("alpha", [4]) == :error
    assert Text.apply("alpha", [6]) == :error

    # Positions before the change, columns in scalar values (😀 is one).
    assert Text.edits("あ😀\nb", [3, [0, "X"], 2]) ==
             {:ok, [%{start: %{line: 0, col: 2}, end: %{line: 0, col: 2}, text: "X"}]}

    assert Text.edits("abc\ndef", [1, [1, "B"], 3, [1], 1]) ==
             {:ok,
              [
                %{start: %{line: 0, col: 1}, end: %{line: 0, col: 2}, text: "B"},
                %{start: %{line: 1, col: 1}, end: %{line: 1, col: 2}, text: ""}
              ]}

    assert Text.edits("ab\ncd", [1, [3, "X", "Y"], 1]) ==
             {:ok, [%{start: %{line: 0, col: 1}, end: %{line: 1, col: 1}, text: "X\nY"}]}
  end

  test "the diff of two texts, split only between characters" do
    assert Text.diff("same", "same") == nil
    assert Text.diff("alpha\nbeta", "alpha\nBETA") == [6, [4, "BETA"]]
    assert Text.diff("aあb", "aいb") == [1, [1, "い"], 1]
    # 😀 and 😁 share their first three bytes.
    assert Text.diff("x😀", "x😁") == [1, [2, "😁"]]
    assert Text.diff("ab", "") == [[2]]
    assert Text.diff("", "a\nb") == [[0, "a", "b"]]
    assert Text.diff("aa", "aaa") == [2, [0, "a"]]
  end

  test "the lines a unified diff changes, in the new text" do
    diff = """
    --- a/x
    +++ b/x
    @@ -1,3 +1,3 @@
     one
    -two
    +TWO
     three
    @@ -9,2 +9,3 @@
     nine
    +added
     ten
    @@ -20,2 +21,1 @@
     twenty
    -gone
    """

    assert Text.changed_lines(diff) == [1, 9, 21]
    assert Text.changed_lines("") == []
  end

  test "a diff applied gives the new text" do
    chars = ["a", "b", "\n", "あ", "😀", "é"]
    random = fn -> for _ <- 1..:rand.uniform(12), into: "", do: Enum.random(chars) end

    for _ <- 1..500 do
      {a, b} = {random.(), random.()}

      case Text.diff(a, b) do
        nil -> assert a == b
        changes -> assert Text.apply(a, changes) == {:ok, b}
      end
    end
  end
end
