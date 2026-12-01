defmodule KiriHub.Kiri.Watcher do
  @moduledoc """
  Keeps the hub on kiri sessions, each followed by a
  `KiriHub.Kiri.Session`. Says `{:session, :up | :down, socket}` on the
  topic `"kiri:sessions"`.

  - By default, the kiri session of its directory (#148): finds it
    (`KiriHub.Kiri.Finder`), and when that kiri ends, looks again every
    second until a kiri works there again
  - `:all` (#153, the hub started without `KIRI_HUB_ONCE`): every kiri that
    left its file in kiri's `sessions` directory and answers, and
    `KIRI_SOCKET`. Each is followed while it lives; the directory is looked
    at every second, and only a socket not followed yet is tried (trying
    one connects to that kiri)

  `current/1` is the session a page shows when it names none: `KIRI_SOCKET`,
  else the closest one working in the hub's directory or above it, else
  (`:all`) the newest. `sessions/1` lists them all, `find/2` gives the one
  of a key (`key/1`: short, for the pages' URLs, `?s=`).

  Options: `:cwd` (default: the hub's working directory), `:socket`
  (`KIRI_SOCKET`, tried first), `:state_dir` (kiri's, for the tests),
  `:every` (milliseconds between two looks), `:name`, `:all`, `:once` (a hub
  of one kiri's, started by `kiri-hub`, #182: when that kiri ends, or its
  `:socket` is gone before it was found, the hub ends with it, by calling
  `:stop`, instead of following another one).
  """

  use GenServer

  alias KiriHub.Kiri.{Conn, Finder, Session}

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  @doc "The socket of the session a page shows when it names none, or nil (also when there is no watcher)."
  def current(server \\ __MODULE__), do: ask(server, :current)

  @doc "Every session followed, the newest first: `%{socket, key, cwd, started}`."
  def sessions(server \\ __MODULE__), do: ask(server, :sessions) || []

  @doc "The socket of the session followed whose key is `key`, or nil."
  def find(server \\ __MODULE__, key), do: Enum.find_value(sessions(server), &(&1.key == key && &1.socket))

  @doc "A session's key: short, the same while its socket's path is (a URL names it, not the path)."
  def key(socket), do: :crypto.hash(:sha256, socket) |> Base.url_encode64(padding: false) |> binary_part(0, 10)

  defp ask(server, what) do
    if GenServer.whereis(server), do: GenServer.call(server, what), else: nil
  end

  @impl true
  def init(opts) do
    send(self(), :look)

    {:ok,
     %{
       cwd: Finder.real(opts[:cwd] || File.cwd!()),
       find: Keyword.take(opts, [:socket, :state_dir]) |> Enum.reject(fn {_, v} -> v in [nil, ""] end),
       every: opts[:every] || 1_000,
       all: opts[:all] == true,
       once: opts[:once] == true,
       stop: opts[:stop] || fn -> System.stop(0) end,
       # socket => %{ref, cwd, started}
       sessions: %{}
     }}
  end

  @impl true
  def handle_call(:current, _from, s), do: {:reply, current_of(s), s}

  def handle_call(:sessions, _from, s) do
    list =
      for {sock, i} <- s.sessions do
        %{socket: sock, key: key(sock), cwd: i.cwd, started: i.started}
      end

    {:reply, Enum.sort_by(list, &{&1.started, &1.socket}, :desc), s}
  end

  @impl true
  def handle_info(:look, %{all: true} = s) do
    s =
      Enum.reduce(candidates(s), s, fn {sock, cwd, started}, s ->
        if Map.has_key?(s.sessions, sock) or not File.exists?(sock) or not Conn.answers?(sock),
          do: s,
          else: follow(s, sock, cwd, started)
      end)

    Process.send_after(self(), :look, s.every)
    {:noreply, s}
  end

  def handle_info(:look, %{sessions: none} = s) when map_size(none) == 0 do
    with sock when is_binary(sock) <- Finder.find(s.cwd, s.find),
         %{sessions: %{^sock => _}} = s <- follow(s, sock, nil, System.os_time(:second)) do
      {:noreply, s}
    else
      _ ->
        # A hub of one kiri's whose kiri has gone before it was found (kiri
        # removes its socket when it ends) has nothing to wait for.
        if s.once and is_binary(s.find[:socket]) and not File.exists?(s.find[:socket]) do
          s.stop.()
        else
          Process.send_after(self(), :look, s.every)
        end

        {:noreply, s}
    end
  end

  def handle_info(:look, s), do: {:noreply, s}

  def handle_info({:DOWN, ref, :process, _, _}, s) do
    case Enum.find(s.sessions, fn {_, i} -> i.ref == ref end) do
      {sock, _} ->
        s = %{s | sessions: Map.delete(s.sessions, sock)}
        say(:down, sock)

        cond do
          s.once -> s.stop.()
          s.all -> :ok
          true -> Process.send_after(self(), :look, s.every)
        end

        {:noreply, s}

      nil ->
        {:noreply, s}
    end
  end

  def handle_info(_, s), do: {:noreply, s}

  # The sessions' files, then KIRI_SOCKET; one kiri once, however named.
  defp candidates(s) do
    given = if sock = s.find[:socket], do: [{sock, nil, 0}], else: []

    (Finder.listed(s.find) ++ given)
    |> Enum.uniq_by(fn {sock, _, _} -> Finder.real(sock) end)
  end

  defp follow(s, sock, cwd, started) do
    case start(sock) do
      {:ok, pid} ->
        ref = Process.monitor(pid)
        info = %{ref: ref, cwd: Finder.real(cwd || cwd_of(pid)), started: started}
        s = %{s | sessions: Map.put(s.sessions, sock, info)}
        say(:up, sock)
        s

      _ ->
        s
    end
  end

  # kiri's working directory, as it says it.
  defp cwd_of(pid) do
    Session.snapshot(pid).state["cwd"] || File.cwd!()
  catch
    :exit, _ -> File.cwd!()
  end

  defp current_of(%{sessions: none}) when map_size(none) == 0, do: nil

  defp current_of(s) do
    given = s.find[:socket]
    given = given && Enum.find(Map.keys(s.sessions), &(Finder.real(&1) == Finder.real(given)))
    here = for {sock, i} <- s.sessions, Finder.inside?(s.cwd, i.cwd), do: {{byte_size(i.cwd), i.started}, sock}
    newest = for {sock, i} <- s.sessions, do: {i.started, sock}

    cond do
      given -> given
      here != [] -> here |> Enum.max() |> elem(1)
      true -> newest |> Enum.max() |> elem(1)
    end
  end

  defp start(sock) do
    case DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {Session, socket: sock}) do
      {:ok, pid} -> {:ok, pid}
      {:error, {:already_started, pid}} -> {:ok, pid}
      error -> error
    end
  end

  defp say(what, sock), do: Phoenix.PubSub.broadcast(KiriHub.PubSub, "kiri:sessions", {:session, what, sock})
end
