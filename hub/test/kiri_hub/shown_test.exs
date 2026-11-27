defmodule KiriHub.ShownTest do
  # A path as the pages show it: relative to kiri's directory.
  use ExUnit.Case, async: true

  test "relative under kiri's directory, through symbolic links; as it is elsewhere" do
    dir = Path.join(System.tmp_dir!(), "kiri-shown-#{System.unique_integer([:positive])}")
    File.mkdir_p!(Path.join(dir, "real/src"))
    File.ln_s!(Path.join(dir, "real"), Path.join(dir, "link"))
    on_exit(fn -> File.rm_rf(dir) end)
    cwd = Path.join(dir, "real")

    assert KiriHub.shown(cwd, Path.join(cwd, "src/a.rs")) == "src/a.rs"
    assert KiriHub.shown(cwd, "src/a.rs") == "src/a.rs"
    # An agent that came by the link (macOS's /var is /private/var).
    assert KiriHub.shown(cwd, Path.join(dir, "link/src/a.rs")) == "src/a.rs"
    assert KiriHub.shown(Path.join(dir, "link"), Path.join(cwd, "src/a.rs")) == "src/a.rs"
    assert KiriHub.shown(cwd, "/etc/hosts") == "/etc/hosts"
  end
end
