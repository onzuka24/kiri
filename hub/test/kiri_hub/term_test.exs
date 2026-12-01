defmodule KiriHub.TermTest do
  # The desk's terminals (#192) on kiri-hub's pty: KIRI_HUB_PTY, else the
  # repository's target/release/kiri-hub (`cargo build --release`). Without
  # it the tests are skipped, and fail on CI.
  use ExUnit.Case, async: false

  alias KiriHub.Term

  @moduletag :pty

  setup_all do
    cond do
      File.exists?(Term.program()) -> :ok
      System.get_env("CI") -> flunk("no kiri-hub at #{Term.program()}: cargo build --release")
      true -> {:ok, skip: true}
    end
  end

  setup c do
    if c[:skip], do: {:ok, skip: true}, else: {:ok, socket: "/nowhere/#{System.unique_integer([:positive])}.sock"}
  end

  defp start(c, id, argv, opts \\ []) do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Term.topic(c.socket, id))
    {:ok, pid} = Term.start([socket: c.socket, id: id, argv: argv, cwd: System.tmp_dir!()] ++ opts)
    on_exit(fn -> Term.stop(c.socket, id) end)
    pid
  end

  # What came on the topic until `text` is in it.
  defp until(text, got \\ "") do
    if String.contains?(got, text) do
      got
    else
      receive do
        {:term, _, {:out, data, _}} -> until(text, got <> data)
      after
        5_000 -> flunk("no #{inspect(text)} in #{inspect(got)}")
      end
    end
  end

  test "typed, sized, shown; kept for a page that comes later; the end told", c do
    if c[:skip], do: :ok, else: run(c)
  end

  defp run(c) do
    start(c, "t1", ["/bin/sh", "-c", "read x; echo got $x; stty size; exit 4"], cols: 90, rows: 20, type: "hi\r")
    until("got hi")
    Term.resize(c.socket, "t1", 120, 40)
    Process.sleep(100)
    assert_receive {:term, "t1", {:exit, 4}}, 5_000
    {:ok, out, at, running} = Term.attach(c.socket, "t1")
    assert out =~ "got hi" and out =~ ~r/\d+ \d+/
    assert at == byte_size(out) and running == false
    # Typing to an ended command does nothing.
    Term.input(c.socket, "t1", "more\r")
  end

  test "closing a terminal hangs up its command", c do
    if c[:skip] do
      :ok
    else
      pid = start(c, "t2", ["/bin/sh", "-c", "echo pid=$$; sleep 30"])
      [_, os] = Regex.run(~r/pid=(\d+)/, until("pid=") |> then(&until("\n", &1)))
      ref = Process.monitor(pid)
      Term.stop(c.socket, "t2")
      assert_receive {:DOWN, ^ref, :process, _, _}
      Process.sleep(500)
      {_, alive} = System.cmd("kill", ["-0", os], stderr_to_stdout: true)
      assert alive != 0, "the command still runs"
      assert Term.attach(c.socket, "t2") == nil
    end
  end
end
