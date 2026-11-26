# The tests with a real kiri (:kiri) need target/release/kiri (or KIRI_BIN).
# CI builds it, so there a missing kiri is a failure; elsewhere they are left out.
kiri = KiriHub.KiriCase.kiri_bin()

cond do
  File.exists?(kiri) ->
    ExUnit.start()

  System.get_env("CI") ->
    raise "no kiri at #{kiri}: build it with `cargo build --release`, or give KIRI_BIN"

  true ->
    IO.puts("Leaving out the tests with a real kiri: no #{kiri} (cargo build --release)")
    ExUnit.start(exclude: [:kiri])
end
