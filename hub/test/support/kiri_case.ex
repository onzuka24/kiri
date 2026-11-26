defmodule KiriHub.KiriCase do
  @moduledoc false
  # Tests with a real kiri (tagged :kiri): a kiri with a screen, as a person
  # runs it, in a pty, listening on a socket in a directory of the test's.
  # The kiri is target/release/kiri of the repository, or KIRI_BIN.

  use ExUnit.CaseTemplate

  alias KiriHub.Kiri.Conn

  using do
    quote do
      import KiriHub.KiriCase
      @moduletag :kiri
    end
  end

  def kiri_bin, do: System.get_env("KIRI_BIN") || Path.expand("../../../target/release/kiri", __DIR__)

  @doc "A new directory for a test. Short: the path of a socket in it is limited to ~100 bytes."
  def tmp_dir! do
    dir = Path.join(System.tmp_dir!(), "kh-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    dir
  end

  @doc """
  Starts a kiri on `file` in `dir`, listening at `dir/name`. A pty is made
  by Python's `pty.spawn`, and what kiri draws is read all the time (a
  terminal does: else kiri waits to write and answers nothing).
  """
  def start_kiri(dir, name \\ "k.sock", file \\ "a.txt") do
    spawner = "import pty, sys; pty.spawn(sys.argv[1:])"
    args = ["-c", spawner, kiri_bin(), "--clean", "--listen", name, file]

    env = [
      {~c"TERM", ~c"xterm"},
      {~c"XDG_STATE_HOME", String.to_charlist(Path.join(dir, "state"))},
      {~c"KIRI_SOCKET", false}
    ]

    me = self()

    reader =
      spawn(fn ->
        port =
          Port.open({:spawn_executable, System.find_executable("python3")}, [
            :binary,
            :exit_status,
            args: args,
            cd: dir,
            env: env
          ])

        {:os_pid, pid} = Port.info(port, :os_pid)
        send(me, {:kiri_pid, self(), pid})
        drain(port)
      end)

    os_pid = receive(do: ({:kiri_pid, ^reader, pid} -> pid))
    socket = Path.join(dir, name)
    wait_until(fn -> Conn.answers?(socket) end, 10_000)
    kiri = %{socket: socket, os_pid: os_pid}
    on_exit(fn -> stop_kiri(kiri) end)
    kiri
  end

  defp drain(port) do
    receive do
      {^port, {:exit_status, _}} -> :ok
      {^port, _} -> drain(port)
    end
  end

  @doc "Quits the kiri (as `:qa!`) and waits until it no longer answers."
  def stop_kiri(kiri) do
    with {:ok, s} <- Conn.open(kiri.socket, [:binary, active: false]) do
      Conn.send_line(s, %{id: 1, method: "quit", params: %{force: true}})
      :gen_tcp.recv(s, 0, 2_000)
      :gen_tcp.close(s)
    end

    wait_until(fn -> not Conn.answers?(kiri.socket) end, 5_000)
    System.cmd("kill", [to_string(kiri.os_pid)], stderr_to_stdout: true)
    :ok
  end

  def wait_until(fun, timeout) do
    cond do
      fun.() ->
        :ok

      timeout <= 0 ->
        raise "timed out"

      true ->
        Process.sleep(50)
        wait_until(fun, timeout - 50)
    end
  end
end
