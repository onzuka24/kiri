defmodule KiriHub.Kiri.Session do
  @moduledoc """
  One kiri (`--listen`), followed through one connection (#148), whoever
  listens in the hub. It joins as a `viewer` named "kiri hub" (not counted
  as an agent) and hands out on `Phoenix.PubSub`, on `topic(socket)`, what
  happens, as `{:kiri, socket, event}`:

  - `{:changed, state}`: kiri's `changed` (its state), the notifications
    of 0.1 seconds read together
  - `{:saved, path}`: a buffer was saved. A save moves no version and kiri
    says nothing of it, so when kiri has been quiet for a second, `state`
    is asked (it is cheap): a buffer modified before and not now was saved
  - `{:agents, agents}`: kiri's `agents_changed`
  - `{:fog, fog}`: the deep fog (`fog` with no flags) when it changes. kiri
    diffs every buffer to answer it, so in a fog it is asked at most every
    2 seconds (out of one at once: then it costs nothing)
  - `{:toggled, params}`, and `{:notice, method, params}` for the others
  - `:gone` when kiri closes the connection; the process ends then

  This is what `tools/kiri_view.py` did for itself. `call/3` sends any
  request and waits for the answer: what may go through the hub, its
  callers decide (`KiriHub.ToolSocket`).

  Its connection's `note` (#256) is the task of kiri's project
  (`KiriHub.Tasks.State.line_for/2` of kiri's `cwd`), which kiri's status
  cells show: it follows the task manager's changes (`KiriHub.Tasks.topic`)
  and kiri's directory, and is sent only when it changes. The task manager
  calls this process (`KiriHub.Tasks.ai_waiting/0`), so this one never
  calls it: it asks for the view with a cast.

  It also tells the task manager of the person's operations
  (`KiriHub.Tasks.operated/2`, a cast): kiri's screen changed between two
  states (`operated?/3`), or an AI session went from waiting for the person
  to working (the person sent a prompt or allowed a tool).
  """

  use GenServer, restart: :temporary

  alias KiriHub.Kiri.Conn

  @batch 100
  @fog_every 2_000
  @quiet 1_000
  @handshake 5_000

  defstruct [
    :socket,
    :sock,
    :state,
    :fog,
    :fog_at,
    :batch,
    :fog_timer,
    :changed,
    :tasks,
    :note,
    buf: "",
    n: 0,
    pending: %{},
    agents: [],
    mods: %{},
    heard: 0,
    fog_due: false,
    fog_asking: false,
    state_asking: false,
    fog_asked: 0
  ]

  def start_link(opts) do
    socket = Keyword.fetch!(opts, :socket)
    GenServer.start_link(__MODULE__, socket, name: via(socket))
  end

  def via(socket), do: {:via, Registry, {KiriHub.Kiri.Registry, socket}}
  def topic(socket), do: "kiri:" <> socket

  @doc "Sends `method` to kiri: `{:ok, result}` or `{:error, error}` (kiri's `code`, `message`, `data`)."
  def call(server, method, params \\ %{}), do: GenServer.call(server, {:call, method, params}, 35_000)

  @doc "What there is now: kiri's `state`, `agents` and `fog`."
  def snapshot(server), do: GenServer.call(server, :snapshot)

  @doc "How many times the fog was asked for (for the tests)."
  def stats(server), do: GenServer.call(server, :stats)

  @impl true
  def init(socket) do
    with {:ok, sock} <- Conn.open(socket, [:binary, active: false, packet: :raw]),
         {:ok, s} <- handshake(%__MODULE__{socket: socket, sock: sock, heard: now()}) do
      :ok = :inet.setopts(sock, active: true)
      :timer.send_interval(@quiet, :quiet)
      Phoenix.PubSub.subscribe(KiriHub.PubSub, KiriHub.Tasks.topic())
      if KiriHub.Tasks.running?(), do: KiriHub.Tasks.send_view(self())
      {:ok, s}
    else
      {:error, reason} -> {:stop, {:kiri, socket, reason}}
    end
  end

  # The first answers are waited for here, so that `snapshot/1` always has
  # them; notifications that come meanwhile are dealt with after.
  defp handshake(s) do
    asks = [
      {"hello", %{name: "kiri hub", role: "viewer"}},
      {"subscribe", %{}},
      {"agents", %{}},
      {"fog", %{}}
    ]

    asks
    |> Enum.with_index(1)
    |> Enum.each(fn {{m, p}, id} -> Conn.send_line(s.sock, %{id: id, method: m, params: p}) end)

    case collect(s.sock, "", %{}, [], length(asks), now() + @handshake) do
      {:ok, %{2 => st, 3 => agents, 4 => fog}, notes, rest} ->
        s = %{
          s
          | n: length(asks),
            buf: rest,
            state: st,
            mods: mods(st),
            agents: agents["agents"] || [],
            fog: fog_of(fog),
            fog_at: now(),
            fog_asked: 1
        }

        {:ok, Enum.reduce(notes, s, &line/2)}

      {:error, _} = error ->
        error
    end
  end

  defp collect(_sock, buf, answers, notes, want, _deadline) when map_size(answers) == want,
    do: {:ok, answers, Enum.reverse(notes), buf}

  defp collect(sock, buf, answers, notes, want, deadline) do
    with {:ok, data} <- :gen_tcp.recv(sock, 0, max(deadline - now(), 0)) do
      {lines, rest} = Conn.lines(buf <> data)

      Enum.reduce_while(lines, {:ok, answers, notes}, fn text, {:ok, a, n} ->
        case Jason.decode(text) do
          {:ok, %{"id" => id, "error" => e}} -> {:halt, {:error, {:refused, id, e}}}
          {:ok, %{"id" => id, "result" => r}} -> {:cont, {:ok, Map.put(a, id, r), n}}
          _ -> {:cont, {:ok, a, [text | n]}}
        end
      end)
      |> case do
        {:ok, a, n} -> collect(sock, rest, a, n, want, deadline)
        error -> error
      end
    end
  end

  @impl true
  def handle_call({:call, method, params}, from, s), do: {:noreply, ask(s, {:from, from}, method, params)}
  def handle_call(:snapshot, _from, s), do: {:reply, %{state: s.state, agents: s.agents, fog: s.fog}, s}
  def handle_call(:stats, _from, s), do: {:reply, %{fog_asked: s.fog_asked}, s}

  @impl true
  def handle_info({:tcp, _, data}, s) do
    {lines, rest} = Conn.lines(s.buf <> data)
    {:noreply, Enum.reduce(lines, %{s | buf: rest}, &line/2)}
  end

  def handle_info({closed, _}, s) when closed in [:tcp_closed, :tcp_error] do
    for {_, {:from, from}} <- s.pending do
      GenServer.reply(from, {:error, %{"code" => 503, "message" => "kiri closed the session"}})
    end

    publish(s, :gone)
    {:stop, :normal, s}
  end

  def handle_info(:flush, s) do
    st = s.changed
    publish(s, {:changed, st})
    {:noreply, %{s | changed: nil, batch: nil} |> refresh(st) |> want_fog()}
  end

  def handle_info(:quiet, s) do
    quiet = now() - s.heard >= @quiet and s.batch == nil and not s.state_asking
    {:noreply, if(quiet, do: ask_state(s), else: s)}
  end

  def handle_info(:fog, s) do
    s = %{s | fog_timer: nil}
    {:noreply, if(s.fog_due, do: ask_fog(s), else: s)}
  end

  def handle_info({:tasks, view}, s), do: {:noreply, noted(%{s | tasks: view.state})}

  def handle_info(_, s), do: {:noreply, s}

  # The note: the task of kiri's project, sent when it changes (none: "").
  defp noted(%{tasks: nil} = s), do: s

  defp noted(s) do
    line = KiriHub.Tasks.State.line_for(s.tasks, s.state["cwd"]) || ""
    if line == (s.note || ""), do: s, else: %{ask(s, :note, "note", %{text: line}) | note: line}
  end

  defp line(text, s) do
    case Jason.decode(text) do
      {:ok, %{"id" => id} = msg} when is_integer(id) -> answer(s, id, msg)
      {:ok, %{"method" => m} = msg} -> notice(%{s | heard: now()}, m, msg["params"] || %{})
      _ -> s
    end
  end

  defp answer(s, id, msg) do
    {kind, pending} = Map.pop(s.pending, id)
    s = %{s | pending: pending}
    result = if Map.has_key?(msg, "error"), do: {:error, msg["error"]}, else: {:ok, msg["result"]}

    case {kind, result} do
      {{:from, from}, _} ->
        GenServer.reply(from, result)
        s

      {:state, {:ok, st}} ->
        refresh(%{s | state_asking: false}, st)

      {:state, _} ->
        %{s | state_asking: false}

      {:fog, r} ->
        s = %{s | fog_asking: false}
        s = if match?({:ok, _}, r), do: set_fog(s, elem(r, 1)), else: s
        if s.fog_due, do: schedule_fog(s), else: s

      _ ->
        s
    end
  end

  defp notice(s, "changed", st) do
    batch = s.batch || Process.send_after(self(), :flush, @batch)
    %{s | changed: st, batch: batch}
  end

  defp notice(s, "agents_changed", params) do
    agents = params["agents"] || []
    if answered?(s.agents, agents), do: KiriHub.Tasks.operated(s.socket, s.state["cwd"])
    publish(s, {:agents, agents})
    s = %{s | agents: agents}
    # The fog coming or going changes no buffer: kiri says
    # `agents_changed` then. Whether it cleared, `state` tells cheaply.
    s = if s.fog["deepfog"] and not s.state_asking, do: ask_state(s), else: s
    want_fog(s)
  end

  defp notice(s, "toggled", params) do
    publish(s, {:toggled, params})
    s
  end

  defp notice(s, method, params) do
    publish(s, {:notice, method, params})
    s
  end

  # kiri's state: which buffers were saved since the last one, and whether
  # the fog came or went (then it is asked for at once).
  defp refresh(s, st) do
    now_mods = mods(st)

    for {path, true} <- s.mods, Map.get(now_mods, path) == false do
      publish(s, {:saved, path})
    end

    if operated?(s.state, st, s.agents), do: KiriHub.Tasks.operated(s.socket, st["cwd"])
    s = noted(%{s | state: st, mods: now_mods})

    if (st["deepfog"] || false) != (s.fog["deepfog"] || false),
      do: want_fog(%{s | fog_at: now() - @fog_every}),
      else: s
  end

  @doc """
  Whether the person operated kiri between two of its states: its screen
  changed (mode, buffer, window, tab page, keys typed so far, directory,
  a cursor or a scroll). A cursor or a scroll that moved only with an edit
  while an AI of this kiri works is the AI's edit moving them: not counted.
  """
  def operated?(nil, _, _), do: false

  def operated?(old, new, agents) do
    keys = ~w(mode buffer window tab pending cwd)
    screen = fn st -> Map.take(st, keys) end
    view = fn st -> {st["cursor"], for(w <- st["windows"] || [], do: {w["id"], w["cursor"], w["top"]})} end

    cond do
      screen.(old) != screen.(new) -> true
      view.(old) == view.(new) -> false
      old["version"] != new["version"] -> not Enum.any?(agents, &(&1["state"] == "working"))
      true -> true
    end
  end

  # An AI session that waited for the person (a prompt, a permission) and works now.
  defp answered?(old, new) do
    waited = for a <- old, a["state"] in ["permission", "reply"], into: MapSet.new(), do: who(a)
    Enum.any?(new, &(&1["state"] == "working" and MapSet.member?(waited, who(&1))))
  end

  defp who(a), do: a["session_id"] || a["agent_pid"] || a["connection"]

  defp mods(st) do
    for %{"path" => path, "modified" => m} <- st["buffers"] || [], is_binary(path), into: %{}, do: {path, m}
  end

  defp want_fog(s), do: schedule_fog(%{s | fog_due: true})

  defp schedule_fog(%{fog_timer: t} = s) when t != nil, do: s
  defp schedule_fog(%{fog_asking: true} = s), do: s

  defp schedule_fog(s) do
    due = if s.fog["deepfog"], do: s.fog_at + @fog_every, else: now()
    %{s | fog_timer: Process.send_after(self(), :fog, max(due - now(), 0))}
  end

  defp ask_fog(s) do
    s = ask(s, :fog, "fog", %{})
    %{s | fog_due: false, fog_at: now(), fog_asking: true, fog_asked: s.fog_asked + 1}
  end

  defp ask_state(s), do: %{ask(s, :state, "state", %{}) | state_asking: true}

  defp set_fog(s, fog) do
    fog = fog_of(fog)
    if fog != s.fog, do: publish(s, {:fog, fog})
    %{s | fog: fog}
  end

  defp fog_of(fog) do
    fog
    |> Map.take(["deepfog", "files", "members"])
    |> Map.put_new("deepfog", false)
    |> Map.put_new("files", [])
  end

  defp ask(s, kind, method, params) do
    n = s.n + 1
    Conn.send_line(s.sock, %{id: n, method: method, params: params})
    %{s | n: n, pending: Map.put(s.pending, n, kind)}
  end

  defp publish(s, event), do: Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket), {:kiri, s.socket, event})

  defp now, do: System.monotonic_time(:millisecond)
end
