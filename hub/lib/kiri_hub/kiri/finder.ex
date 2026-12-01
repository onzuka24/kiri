defmodule KiriHub.Kiri.Finder do
  @moduledoc """
  Finds the socket of the `kiri --listen` session for a directory, as
  kiri's `server::find_session` and the MCP bridge's `find_session` do:
  `KIRI_SOCKET` (given as `:socket`) when a kiri answers there, else of the
  sessions working in the directory or in one above it, the closest, then
  the newest. Each session leaves `<state>/kiri/sessions/<pid>.json`; one
  whose socket does not answer is skipped (its file is left, as kiri does).
  """

  alias KiriHub.Kiri.Conn

  @doc "kiri's state directory (`undo::state_dir`)."
  def state_dir do
    case System.get_env("XDG_STATE_HOME") do
      s when s in [nil, ""] -> Path.expand("~/.local/state/kiri")
      s -> Path.join(s, "kiri")
    end
  end

  def find(cwd, opts \\ []) do
    given = Keyword.get(opts, :socket)

    if is_binary(given) and given != "" and Conn.answers?(given) do
      given
    else
      opts |> Keyword.get_lazy(:state_dir, &state_dir/0) |> Path.join("sessions") |> find_in(cwd)
    end
  end

  def find_in(dir, cwd) do
    here = real(cwd)

    dir
    |> Path.join("*.json")
    |> Path.wildcard()
    |> Enum.flat_map(&candidate(&1, here))
    |> Enum.sort(:desc)
    |> Enum.find_value(fn {_, sock} -> Conn.answers?(sock) && sock end)
  end

  @doc """
  Every session's file in kiri's `sessions` directory (`:state_dir`), alive
  or not, as `{socket, cwd, started}` (#153: the hub of every kiri).
  """
  def listed(opts \\ []) do
    opts
    |> Keyword.get_lazy(:state_dir, &state_dir/0)
    |> Path.join("sessions/*.json")
    |> Path.wildcard()
    |> Enum.flat_map(fn file ->
      with {:ok, text} <- File.read(file),
           {:ok, %{"cwd" => cwd, "socket" => sock} = info} when is_binary(cwd) and is_binary(sock) <-
             Jason.decode(text) do
        [{sock, cwd, info["started"] || 0}]
      else
        _ -> []
      end
    end)
  end

  defp candidate(file, here) do
    with {:ok, text} <- File.read(file),
         {:ok, %{"cwd" => top, "socket" => sock} = info} when is_binary(top) and is_binary(sock) <-
           Jason.decode(text),
         top = real(top),
         true <- inside?(here, top) do
      [{{byte_size(top), info["started"] || 0}, sock}]
    else
      _ -> []
    end
  end

  @doc "Whether `here` is `top` or under it (both real paths)."
  def inside?(here, top), do: here == top or String.starts_with?(here, String.trim_trailing(top, "/") <> "/")

  @doc "`path` with its symbolic links followed (macOS's `/var` is `/private/var`)."
  def real(path, depth \\ 0)
  def real(path, depth) when depth > 40, do: Path.expand(path)

  def real(path, depth) do
    [root | parts] = path |> Path.expand() |> Path.split()

    Enum.reduce(parts, root, fn part, acc ->
      p = Path.join(acc, part)

      case :file.read_link_all(p) do
        {:ok, target} -> real(Path.expand(to_string(target), acc), depth + 1)
        _ -> p
      end
    end)
  end
end
