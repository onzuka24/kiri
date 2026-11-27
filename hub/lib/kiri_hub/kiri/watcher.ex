defmodule KiriHub.Kiri.Watcher do
  @moduledoc """
  Keeps the hub on the kiri session of its directory (#148): finds it
  (`KiriHub.Kiri.Finder`), starts a `KiriHub.Kiri.Session` for it, and
  when that kiri ends, looks again every second until a kiri works there
  again. Says `{:session, :up | :down, socket}` on the topic
  `"kiri:sessions"`.

  Options: `:cwd` (default: the hub's working directory), `:socket`
  (`KIRI_SOCKET`, tried first), `:state_dir` (kiri's, for the tests),
  `:every` (milliseconds between two looks), `:name`, `:once` (a hub of one
  kiri's, started by `hub/bin/kiri-hub`, #182: when that kiri ends, or its
  `:socket` is gone before it was found, the hub ends with it, by calling
  `:stop`, instead of following another one).
  """

  use GenServer

  alias KiriHub.Kiri.{Finder, Session}

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  @doc "The socket of the session followed now, or nil (also when there is no watcher)."
  def current(server \\ __MODULE__) do
    if GenServer.whereis(server), do: GenServer.call(server, :current), else: nil
  end

  @impl true
  def init(opts) do
    send(self(), :look)

    {:ok,
     %{
       cwd: opts[:cwd] || File.cwd!(),
       find: Keyword.take(opts, [:socket, :state_dir]) |> Enum.reject(fn {_, v} -> v in [nil, ""] end),
       every: opts[:every] || 1_000,
       once: opts[:once] == true,
       stop: opts[:stop] || fn -> System.stop(0) end,
       session: nil
     }}
  end

  @impl true
  def handle_call(:current, _from, s), do: {:reply, s.session && elem(s.session, 0), s}

  @impl true
  def handle_info(:look, %{session: nil} = s) do
    with sock when is_binary(sock) <- Finder.find(s.cwd, s.find),
         {:ok, pid} <- start(sock) do
      ref = Process.monitor(pid)
      say(:up, sock)
      {:noreply, %{s | session: {sock, ref}}}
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

  def handle_info({:DOWN, ref, :process, _, _}, %{session: {sock, ref}} = s) do
    say(:down, sock)

    if s.once do
      s.stop.()
    else
      Process.send_after(self(), :look, s.every)
    end

    {:noreply, %{s | session: nil}}
  end

  def handle_info(_, s), do: {:noreply, s}

  defp start(sock) do
    case DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {Session, socket: sock}) do
      {:ok, pid} -> {:ok, pid}
      {:error, {:already_started, pid}} -> {:ok, pid}
      error -> error
    end
  end

  defp say(what, sock), do: Phoenix.PubSub.broadcast(KiriHub.PubSub, "kiri:sessions", {:session, what, sock})
end
