defmodule KiriHub.View.DiffTest do
  use ExUnit.Case, async: true

  alias KiriHub.View.Diff

  test "the unified diff, as diff -u writes it" do
    a = ~w(a b c d e f g h i j k l m n)
    b = ~w(a b c D e f g h i j k l n)

    assert Diff.unified("x", a, b) ==
             Enum.join(
               ["--- a/x", "+++ b/x"] ++
                 ["@@ -1,7 +1,7 @@", " a", " b", " c", "-d", "+D", " e", " f", " g"] ++
                 ["@@ -10,5 +10,4 @@", " j", " k", " l", "-m", " n"],
               "\n"
             )

    assert Diff.unified("x", a, a) == ""
    assert Diff.unified("x", [], ["new"]) == "--- a/x\n+++ b/x\n@@ -0,0 +1 @@\n+new"
    assert Diff.unified("x", ["old"], []) == "--- a/x\n+++ b/x\n@@ -1 +0,0 @@\n-old"
  end

  test "changes 6 lines apart are one hunk, 7 apart two" do
    a = Enum.map(1..20, &"l#{&1}")
    six = a |> List.replace_at(2, "X") |> List.replace_at(9, "Y")
    seven = a |> List.replace_at(2, "X") |> List.replace_at(10, "Y")
    assert Diff.unified("x", a, six) |> String.split("\n") |> Enum.count(&String.starts_with?(&1, "@@")) == 1
    assert Diff.unified("x", a, seven) |> String.split("\n") |> Enum.count(&String.starts_with?(&1, "@@")) == 2
  end

  test "a changed line gets the time; where lines went, the line there gets it too" do
    assert Diff.heat(~w(a b c), [1, 2, 3], ~w(a B c), 9) == [1, 9, 3]
    assert Diff.heat(~w(a b c), [1, 2, 3], ~w(a x b c), 9) == [1, 9, 2, 3]
    assert Diff.heat(~w(a b c), [1, 2, 3], ~w(a c), 9) == [1, 9]
    assert Diff.heat(~w(a b), [1, 2], [], 9) == []
  end

  test "the Mermaid sources of Markdown blocks and of .mmd files" do
    md = ["# t", "```mermaid", "graph TD", "  A-->B", "```", "", "```sh", "ls", "```", "~~~mermaid", "", "~~~"]
    assert Diff.diagrams("d.md", md) == ["graph TD\n  A-->B"]
    assert Diff.diagrams("d.mmd", ["", "graph LR", ""]) == ["graph LR"]
    assert Diff.diagrams("d.txt", md) == []
  end
end
