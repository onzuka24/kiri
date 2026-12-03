defmodule KiriHub.LookoutTest do
  # What the desk's lookout panel asks the lookout (#102, #192), in the
  # language the hub was built with (`KIRI_HUB_LANG`, `ja` by default).
  use ExUnit.Case, async: true

  alias KiriHub.Lookout

  test "the requests, each with its key, its button's name and its text" do
    assert Lookout.lang() in ["ja", "en"]
    asks = Lookout.asks()
    assert Enum.map(asks, & &1.key) == ["now", "keep", "explain"]
    # Each says how to tell: the agents read it with kiri_lookouts.
    for a <- Enum.take(asks, 2), do: assert(a.text =~ "kiri_report")
    assert Lookout.ask("now") == hd(asks).text
    assert Lookout.ask("nope") == nil
  end

  test "the focus file is made from the template once, never written over" do
    dir = Path.join(System.tmp_dir!(), "kiri-lookout-#{System.unique_integer([:positive])}")
    on_exit(fn -> File.rm_rf(dir) end)
    File.mkdir_p!(dir)
    path = Path.join(dir, Lookout.focus_file())

    assert Lookout.prepare(dir) == :ok
    assert File.read!(path) == Lookout.template()
    File.write!(path, "mine\n")
    assert Lookout.prepare(dir) == :ok
    assert File.read!(path) == "mine\n"
  end
end
