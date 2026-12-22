defmodule KiriHubWeb.GameLive do
  @moduledoc """
  A werewolf game of `tools/kiri_wolf.py` in the browser (#164), for those
  watching: `/game?name=…` shows the game's rooms side by side (the day
  room, the werewolves' room, the GM's record, and the person's own room
  when a person plays) as bubbles, and at the top where the game is and
  every player with their role, whether they are out, and who is typing.

  It shows everything, the secrets too: a page for watching, not for
  playing. The rooms are kiri's buffers, read again (`get_text`) when their
  version moves; `game.json` is read from the disk when a room changes and
  every second (the GM writes it after its last message).
  """

  use KiriHubWeb, :live_view

  alias KiriHub.Chat
  alias KiriHub.Kiri.Session
  alias KiriHubWeb.{ChatLive, Pick}

  @rooms [{"day", "day"}, {"wolves", "werewolves"}, {"gm", "the GM's record"}]
  @tick 1_000

  @impl true
  def mount(params, _session, socket) do
    # The kiri the page names (`?s=`, #153), else the one the hub puts first.
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        chat: true,
        pick: pick,
        state: :connecting,
        name: params["name"],
        token: params["t"],
        sock: nil,
        session: nil,
        cwd: "",
        dir: nil,
        game: nil,
        stamp: nil,
        rooms: [],
        typing: MapSet.new()
      )
      |> KiriHubWeb.Title.put("game", sock)

    if connected?(socket) do
      case KiriHub.Invites.find(get_connect_params(socket)["t"]) do
        nil -> {:ok, assign(socket, state: :refused)}
        _ -> {:ok, socket |> assign(token: get_connect_params(socket)["t"]) |> open(sock)}
      end
    else
      {:ok, socket}
    end
  end

  defp open(socket, nil), do: assign(socket, state: :none)

  defp open(socket, sock) do
    case Registry.lookup(KiriHub.Kiri.Registry, sock) do
      [{session, _}] ->
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(sock))
        snap = Session.snapshot(session)
        cwd = snap.state["cwd"] || ""
        socket = assign(socket, sock: sock, session: session, cwd: cwd, state: :live) |> typing(snap.agents || [])

        case Chat.game_dir(cwd, socket.assigns.name) do
          nil ->
            assign(socket, state: :bad_game)

          dir ->
            socket = socket |> assign(dir: dir) |> load()

            if socket.assigns.game do
              Process.send_after(self(), :tick, @tick)
              socket |> assign(rooms: rooms(socket.assigns.game, dir)) |> read_all(snap.state)
            else
              assign(socket, state: :no_game)
            end
        end

      [] ->
        assign(socket, state: :none)
    end
  end

  # game.json, read again when it changed on the disk.
  defp load(%{assigns: %{dir: dir, stamp: stamp}} = socket) do
    case File.stat(Path.join(dir, "game.json"), time: :posix) do
      {:ok, %File.Stat{mtime: t, size: s}} when {t, s} != stamp ->
        case Chat.game(dir) do
          nil -> socket
          g -> assign(socket, game: g, stamp: {t, s})
        end

      _ ->
        socket
    end
  end

  defp rooms(game, dir) do
    you = get_in(game, ["rooms", "you"])
    mine = if is_binary(you), do: [{"you", Path.rootname(you)}], else: []

    for {key, label} <- @rooms ++ mine do
      file = if key == "you", do: you, else: "#{key}.md"
      %{key: key, label: label, abs: Path.join(dir, file), version: nil, topic: "", items: []}
    end
  end

  defp human(game) do
    Enum.find_value(game["players"] || [], "人", fn p -> if p["human"], do: p["name"] end)
  end

  # Every room whose version moved (or not read yet, once its file is there).
  defp read_all(socket, st) do
    %{cwd: cwd, game: game, session: session} = socket.assigns

    rooms =
      for r <- socket.assigns.rooms do
        v = Chat.version(st, r.abs, cwd)

        if (v == nil and File.exists?(r.abs)) or (v != nil and v != r.version) do
          case Session.call(session, "get_text", %{path: r.abs}) do
            {:ok, %{"text" => text, "version" => v}} ->
              room = Chat.parse(text, human(game))
              %{r | version: v, topic: room.topic, items: room.items}

            _ ->
              r
          end
        else
          r
        end
      end

    assign(socket, rooms: rooms)
  end

  defp typing(socket, agents) do
    mark = Chat.typing_mark()

    names =
      for %{"name" => n} <- agents, is_binary(n), String.ends_with?(n, mark), do: String.replace_suffix(n, mark, "")

    assign(socket, typing: MapSet.new(names))
  end

  @impl true
  def handle_info({:kiri, _, {:changed, st}}, %{assigns: %{game: g}} = socket) when g != nil,
    do: {:noreply, socket |> load() |> read_all(st)}

  def handle_info({:kiri, _, {:agents, agents}}, socket), do: {:noreply, typing(socket, agents)}
  def handle_info({:kiri, _, :gone}, socket), do: {:noreply, assign(socket, state: :gone)}
  def handle_info({:kiri, _, _}, socket), do: {:noreply, socket}

  def handle_info(:tick, socket) do
    Process.send_after(self(), :tick, @tick)
    {:noreply, load(socket)}
  end

  @impl true
  def render(assigns) do
    ~H"""
    <header>
      <b>kiri hub</b>
      <a href={Pick.url("/", @token, @pick)}>window</a>
      · <a href={Pick.url("/chat", @token, @pick)}>rooms</a>
      <span :if={@game}>
        · <b id="game">{@name}</b> <span id="phase" class={phase_class(@game)}>{phase(@game)}</span>
      </span>
      <div :if={@game} id="players">
        <span
          :for={p <- @game["players"] || []}
          class={[
            "player",
            "c#{ChatLive.colour(p["name"])}",
            not p["alive"] && "dead",
            MapSet.member?(@typing, p["name"]) && "typing"
          ]}
          title={p["how"]}
        >
          {p["name"]} <span class="role">{p["role_name"]}{if p["human"], do: " · person"}</span>
        </span>
      </div>
      <div id="status">{status(@state)}</div>
    </header>
    <main :if={@game} id="game-rooms">
      <section :for={r <- @rooms} id={"room-" <> r.key} class={["room", "room-" <> r.key]}>
        <h2>{r.label}</h2>
        <div class="log">
          <ChatLive.bubbles id={r.key <> "-"} topic={r.topic} items={r.items} me={nil} />
        </div>
      </section>
    </main>
    """
  end

  defp phase(%{"phase" => "night", "day" => d}), do: "night #{d}"
  defp phase(%{"phase" => "day", "day" => d}), do: "day #{d + 1}: talking"
  defp phase(%{"phase" => "vote", "day" => d}), do: "day #{d + 1}: voting"
  defp phase(%{"phase" => "end", "winner" => "village"}), do: "over: the village wins"
  defp phase(%{"phase" => "end", "winner" => "wolves"}), do: "over: the werewolves win"
  defp phase(%{"phase" => "end"}), do: "stopped"
  defp phase(_), do: "starting"

  defp phase_class(%{"phase" => "end"}), do: "waiting"
  defp phase_class(_), do: "idle"

  defp status(:connecting), do: "connecting…"
  defp status(:refused), do: "the URL needs the token the hub printed at its start"
  defp status(:none), do: "no kiri session (kiri --listen, or :Listen in kiri)"
  defp status(:bad_game), do: "a game's name is a plain name (the directory .kiri/chat/<name>/)"
  defp status(:no_game), do: "no such game: tools/kiri_wolf.py makes one"
  defp status(:gone), do: "the kiri session has ended: reload the page"
  defp status(:live), do: ""
end
