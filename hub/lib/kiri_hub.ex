defmodule KiriHub do
  @moduledoc """
  The hub (#7): the place for the programs outside kiri, and what hands out
  what happens in a kiri session to them, to browsers and to other tools.
  kiri works the same without it.
  """

  @mermaid_cdn "https://cdn.jsdelivr.net/npm/mermaid@11.4.1/dist/mermaid.min.js"

  @doc "The key of the person at this machine (`?t=`), made at each start (config/runtime.exs); others get theirs from `KiriHub.Invites`."
  def token, do: Application.fetch_env!(:kiri_hub, :token)

  @doc "The window's URL with `key` (the person at this machine's by default)."
  def url(key \\ token()) do
    "http://127.0.0.1:#{port()}/?t=#{key}"
  end

  @doc "A page's URL with the person at this machine's key, and the session's key (`s`, #153) when given."
  def page_url(path, session \\ nil) do
    "http://127.0.0.1:#{port()}" <> KiriHubWeb.Pick.url(path, token(), session && KiriHub.Kiri.Watcher.key(session))
  end

  @doc """
  `path` as shown on a page: relative to `cwd` (kiri's directory) when it is
  under it, else as it is. Symbolic links in either are followed, so that
  an agent's `/var/…` is under kiri's `/private/var/…` (macOS).
  """
  def shown(cwd, path) do
    abs = Path.expand(path, cwd)

    case relative(abs, cwd) do
      nil -> relative(real(abs), real(cwd)) || path
      rel -> rel
    end
  end

  defp relative(abs, cwd) do
    rel = Path.relative_to(abs, cwd)
    if Path.type(rel) == :absolute, do: nil, else: rel
  end

  # `path` with the symbolic links on the way to it followed (a link's
  # target too, which may go through another; at most 40, as the system).
  defp real(path, depth \\ 0) do
    [root | parts] = Path.split(path)

    Enum.reduce(parts, root, fn part, at ->
      next = Path.join(at, part)

      case File.read_link(next) do
        {:ok, target} when depth < 40 -> real(Path.expand(target, at), depth + 1)
        _ -> next
      end
    end)
  end

  @doc """
  The port the hub listens on (127.0.0.1 only): the one it was given, or,
  given 0 (`KIRI_HUB_PORT=0`, a hub of one kiri's, #182), the one the system
  chose.
  """
  def port do
    case KiriHubWeb.Endpoint.config(:http)[:port] do
      0 -> bound_port()
      port -> port
    end
  end

  defp bound_port do
    case KiriHubWeb.Endpoint.server_info(:http) do
      {:ok, {_ip, port}} -> port
      _ -> 0
    end
  catch
    :exit, _ -> 0
  end

  @doc """
  Stops the hub (the tools' socket's `quit`, `kiri-hub --stop`, `/all`'s
  button): `:ok`, and the hub stops a moment later (once the answer has
  gone); or, without `force`, `{:unsaved, paths}` while a kiri the hub
  started (#195) has unsaved buffers, which would end with it. The tests
  stop nothing (`config :kiri_hub, :stop`).
  """
  def quit(force \\ false) do
    case if(force, do: [], else: KiriHub.Projects.unsaved()) do
      list when is_list(list) and list != [] ->
        {:unsaved, for(u <- list, f <- u.files, do: Path.expand(f, u.dir))}

      _ ->
        stop = Application.get_env(:kiri_hub, :stop, fn -> System.stop(0) end)

        spawn(fn ->
          Process.sleep(200)
          stop.()
        end)

        :ok
    end
  end

  @doc "mermaid.js on the CDN, at a pinned version (as `tools/kiri_view.py` had it)."
  def mermaid_cdn, do: @mermaid_cdn

  @doc "A local mermaid.min.js to use instead of the CDN (`KIRI_HUB_MERMAID`), or nil."
  def mermaid_file, do: Application.get_env(:kiri_hub, :mermaid)

  @doc """
  Whether a row of kiri's `agents` is a lookout's (#102): `ghost` is its role
  from a kiri of before #188.
  """
  def lookout?(%{"role" => role}), do: role in ["lookout", "ghost"]
  def lookout?(_), do: false
end
