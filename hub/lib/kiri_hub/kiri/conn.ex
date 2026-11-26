defmodule KiriHub.Kiri.Conn do
  @moduledoc """
  A Unix socket to a kiri (`--listen`), and the JSON lines on it.

  The path of a Unix socket is limited to about 100 bytes. kiri reaches a
  longer one from its directory (`server::connect`), but the working
  directory belongs to the whole BEAM, so the hub reaches it through a
  symbolic link with a short name, in a directory of its own.
  """

  @max 100

  @doc "Connects to the socket at `path` (by default, sending each line to the caller)."
  def open(path, opts \\ [:binary, active: true, packet: :raw], timeout \\ 2_000) do
    with {:ok, short} <- short(path) do
      :gen_tcp.connect({:local, short}, 0, opts, timeout)
    end
  end

  @doc "Whether a program answers at `path` (a kiri that died leaves its socket's file)."
  def answers?(path) do
    case open(path, [:binary, active: false], 500) do
      {:ok, s} ->
        :gen_tcp.close(s)
        true

      _ ->
        false
    end
  end

  def send_line(sock, msg), do: :gen_tcp.send(sock, [Jason.encode_to_iodata!(msg), ?\n])

  @doc "The complete lines in `buf`, and what is left after the last one."
  def lines(buf) do
    {done, [rest]} = buf |> :binary.split("\n", [:global]) |> Enum.split(-1)
    {Enum.reject(done, &(&1 == "")), rest}
  end

  defp short(path) when byte_size(path) < @max, do: {:ok, path}

  defp short(path) do
    dir = Path.join(System.tmp_dir!(), "kiri-hub-links")
    name = :crypto.hash(:sha256, path) |> Base.url_encode64(padding: false) |> binary_part(0, 16)
    link = Path.join(dir, name <> ".sock")

    with :ok <- private_dir(dir) do
      case File.ln_s(path, link) do
        :ok -> {:ok, link}
        {:error, :eexist} -> relink(path, link)
        error -> error
      end
    end
  end

  defp relink(path, link) do
    case File.read_link(link) do
      {:ok, ^path} ->
        {:ok, link}

      _ ->
        File.rm(link)
        with :ok <- File.ln_s(path, link), do: {:ok, link}
    end
  end

  # Only the hub's user may put links there: a link is where the hub then
  # connects. chmod fails on a directory of someone else's.
  defp private_dir(dir) do
    with :ok <- File.mkdir_p(dir),
         :ok <- File.chmod(dir, 0o700),
         {:ok, %File.Stat{type: :directory}} <- File.lstat(dir) do
      :ok
    else
      {:ok, _} -> {:error, {:not_a_directory, dir}}
      error -> error
    end
  end
end
