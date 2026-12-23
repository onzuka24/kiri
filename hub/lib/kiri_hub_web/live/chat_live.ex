defmodule KiriHubWeb.ChatLive do
  @moduledoc """
  The chat rooms of `tools/kiri_chat.py` in the browser (#165): `/chat`
  lists the rooms of the kiri the page names (`?s=`, #153; else the one
  the hub puts first) (`.kiri/chat/*.md` in its directory), `/chat?room=…` shows one as a chat: a bubble a message,
  each name its colour, the members in the room and who of them is
  typing (a member is named `アキ（入力中）` while it types, #163).

  The room is the buffer in kiri, read with `get_text` whenever its
  version moves (it is opened in kiri if it is not open). Nothing of the
  room is kept here but what it shows.

  A page whose key may write (#161) says things into the room through the
  person's own connection (`KiriHub.Kiri.Resident`), as `### name HH:MM`
  under the key's name (the person at this machine names themself, as on
  the editor's page), and saves the room: the members then answer it as
  any message. `/close` alone closes the room. A message goes above the
  paragraph a person is typing in kiri, as the members' do
  (`KiriHub.Chat.place/3`), with `if_version`: when the room changed
  meanwhile it is placed again.
  """

  use KiriHubWeb, :live_view

  alias KiriHub.Chat
  alias KiriHub.Kiri.{Resident, Session}
  alias KiriHubWeb.Pick

  @tries 20

  @impl true
  def mount(params, _session, socket) do
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        chat: true,
        pick: pick,
        state: :connecting,
        room: params["room"],
        token: params["t"],
        invite: nil,
        sock: nil,
        session: nil,
        cwd: "",
        abs: nil,
        version: nil,
        title: "",
        topic: "",
        items: [],
        rooms: [],
        games: [],
        agents: [],
        members: [],
        me: nil,
        resident: nil,
        writable: false,
        said: nil
      )
      |> KiriHubWeb.Title.put("chat", sock)

    if connected?(socket) do
      t = get_connect_params(socket)["t"]

      case KiriHub.Invites.find(t) do
        nil -> {:ok, assign(socket, state: :refused)}
        who -> {:ok, socket |> assign(token: t, invite: who) |> open(sock)}
      end
    else
      {:ok, socket}
    end
  end

  # The key may write now (it may have been taken back since the page opened).
  defp may_write?(socket) do
    match?(%{write: true}, socket.assigns.invite && KiriHub.Invites.find(socket.assigns.token))
  end

  defp open(socket, nil), do: assign(socket, state: :none)

  defp open(socket, sock) do
    case Registry.lookup(KiriHub.Kiri.Registry, sock) do
      [{session, _}] ->
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(sock))
        snap = Session.snapshot(session)
        cwd = snap.state["cwd"] || ""
        socket = assign(socket, sock: sock, session: session, cwd: cwd, agents: snap.agents || [], state: :live)

        case socket.assigns.room do
          nil -> assign(socket, rooms: Chat.rooms(cwd), games: Chat.games(cwd))
          room -> enter(socket, room, snap.state)
        end

      [] ->
        assign(socket, state: :none)
    end
  end

  defp enter(socket, room, st) do
    %{cwd: cwd, sock: sock} = socket.assigns

    case Chat.path(cwd, room) do
      nil ->
        assign(socket, state: :bad_room)

      abs ->
        if File.exists?(abs) or version(st, abs, cwd) != nil do
          me = if may_write?(socket), do: name(socket)
          resident = if me, do: resident(sock, me)

          socket
          |> assign(abs: abs, me: resident && me, resident: resident, writable: resident != nil)
          |> read()
          |> members()
        else
          assign(socket, state: :no_room)
        end
    end
  end

  # The person at this machine names themself on the page; anyone else is
  # the name of their key.
  defp name(%{assigns: %{invite: %{name: "local"}}} = socket) do
    name = get_connect_params(socket)["name"]
    name = if is_binary(name), do: name |> String.trim() |> String.slice(0, 40), else: ""
    if name == "", do: "browser", else: name
  end

  defp name(socket), do: socket.assigns.invite.name

  defp resident(sock, name) do
    case Resident.start(sock, name) do
      {:ok, pid} -> pid
      _ -> nil
    end
  end

  # The room's text, read again.
  defp read(socket) do
    %{session: session, abs: abs} = socket.assigns

    case Session.call(session, "get_text", %{path: abs}) do
      {:ok, %{"text" => text, "version" => v}} ->
        room = Chat.parse(text)
        assign(socket, version: v, title: room.title, topic: room.topic, items: room.items)

      {:error, e} ->
        assign(socket, said: message(e))
    end
  end

  defp version(st, abs, cwd), do: Chat.version(st, abs, cwd)

  # Who is in the room: the agents and people whose last file is it, but
  # this page's own connection.
  defp members(%{assigns: %{abs: abs, agents: agents, cwd: cwd, me: me}} = socket) when is_binary(abs) do
    mark = Chat.typing_mark()

    members =
      for a <- agents,
          a["role"] in ["agent", "resident"],
          name = a["name"] || a["agent"] || "##{a["connection"]}",
          not (a["role"] == "resident" and name == me),
          is_binary(a["file"]) and same_file?(Path.expand(a["file"], cwd), abs) do
        typing = String.ends_with?(name, mark)
        %{name: if(typing, do: String.replace_suffix(name, mark, ""), else: name), typing: typing}
      end

    assign(socket, members: Enum.sort_by(members, & &1.name))
  end

  defp members(socket), do: socket

  defp same_file?(a, b), do: Chat.same_file?(a, b)

  @impl true
  def handle_event("say", %{"text" => text}, socket) do
    text = Chat.clean(text)

    cond do
      text == "" ->
        {:noreply, socket}

      socket.assigns.resident == nil or not may_write?(socket) ->
        {:noreply, assign(socket, said: "read only")}

      true ->
        case say(socket, text, @tries) do
          :ok -> {:noreply, socket |> assign(said: nil) |> push_event("sent", %{})}
          {:error, e} -> {:noreply, assign(socket, said: message(e))}
        end
    end
  end

  # Into the room: placed on the text as it is now, refused if it changes
  # before the edit (`if_version`), then placed again.
  defp say(socket, text, tries) do
    %{session: session, abs: abs, resident: r, me: me, cwd: cwd} = socket.assigns
    message = if text == "/close", do: text, else: Chat.message(me, text)

    with {:ok, st} <- Session.call(session, "state"),
         {:ok, %{"text" => t, "version" => v}} <- Session.call(session, "get_text", %{path: abs}) do
      lines = String.split(t, "\n")
      draft = if typing_here?(st, abs, cwd), do: Chat.drafting(lines, get_in(st, ["cursor", "line"]))
      {line, col, ins} = Chat.place(lines, draft, message)
      at = %{line: line, col: col}

      case Resident.edits(r, abs, [%{start: at, end: at, text: ins, expect: ""}], v) do
        {:ok, _} ->
          with {:ok, _} <- Resident.save(r, abs), do: :ok

        {:error, %{"code" => 409}} when tries > 1 ->
          Process.sleep(20)
          say(socket, text, tries - 1)

        error ->
          error
      end
    end
  end

  # A person in kiri is typing in the room: insert mode, the room the current buffer.
  defp typing_here?(st, abs, cwd) do
    st["mode"] in ["INSERT", "REPLACE"] and is_binary(st["path"]) and same_file?(Path.expand(st["path"], cwd), abs)
  end

  defp message(%{"message" => m}), do: m
  defp message(m) when is_binary(m), do: m
  defp message(m), do: inspect(m)

  @impl true
  def handle_info({:kiri, _, {:changed, st}}, %{assigns: %{abs: abs}} = socket) when is_binary(abs) do
    v = version(st, abs, socket.assigns.cwd)
    {:noreply, if(v == nil or v != socket.assigns.version, do: read(socket), else: socket)}
  end

  def handle_info({:kiri, _, {:agents, agents}}, socket),
    do: {:noreply, socket |> assign(agents: agents) |> members()}

  def handle_info({:kiri, _, :gone}, socket), do: {:noreply, assign(socket, state: :gone, writable: false)}
  def handle_info({:kiri, _, _}, socket), do: {:noreply, socket}

  @impl true
  def render(assigns) do
    ~H"""
    <header>
      <.nav token={@token} pick={@pick} here={if @abs, do: nil, else: :chat} show={[:chat]} />
      <span :if={@abs}>
        · <b id="room">{if @title != "", do: @title, else: @room}</b>
        <span :if={@state == :live and not @writable} class="idle">read only</span>
      </span>
      <span :if={@abs} id="members">
        <span :for={m <- @members} class={["member", "c#{colour(m.name)}", m.typing && "typing"]}>{m.name}</span>
      </span>
      <span :if={local?(@invite)} class="name">
        name <input id="name" phx-update="ignore" size="12" placeholder="browser" />
      </span>
      <span :if={not local?(@invite)} class="name">{@invite.name}</span>
      <div id="status">{status(@state)}</div>
    </header>
    <main :if={@abs} id="chat">
      <div id="log" class="log">
        <.bubbles id="m" topic={@topic} items={@items} me={@me} />
      </div>
      <div id="typing">
        <span :for={m <- Enum.filter(@members, & &1.typing)} class={"c#{colour(m.name)}"}>{m.name} is typing…</span>
      </div>
      <form id="say" phx-submit="say" phx-hook="ChatBox">
        <input
          name="text"
          autocomplete="off"
          disabled={not @writable}
          placeholder={if @writable, do: "say something as #{@me} (/close closes the room)", else: "read only"}
        />
        <button disabled={not @writable}>say</button>
        <span :if={@said} id="said" class="waiting">{@said}</span>
      </form>
    </main>
    <div :if={@state == :live and @room == nil} id="rooms">
      <ul :if={@rooms != []}>
        <li :for={r <- @rooms}><a href={Pick.url("/chat", @token, @pick, room: r.name)}>{r.name}</a></li>
      </ul>
      <ul :if={@games != []} id="games">
        <li :for={g <- @games}>
          <a href={Pick.url("/game", @token, @pick, name: g.name)}>{g.name}</a> <span class="idle">werewolf</span>
        </li>
      </ul>
      <p :if={@rooms == [] and @games == []} class="none">
        no rooms in {Path.join(@cwd, ".kiri/chat")}: start one with
        <code>python3 tools/kiri_chat.py room &lt;room&gt; --cast tools/chat/cast.md</code>
      </p>
    </div>
    """
  end

  @doc """
  A room's topic and messages as bubbles (also the game's page, #164): each
  name its colour, the GM's notices (`GM`) in the middle, `me`'s on the
  right. `id` starts the ids of the messages.
  """
  def bubbles(assigns) do
    ~H"""
    <div>
      <div :if={@topic != ""} class="topic">{@topic}</div>
      <%= for {it, i} <- Enum.with_index(@items) do %>
        <div :if={it.kind == :close} id={"#{@id}#{i}"} class="closed">closed</div>
        <div
          :if={it.kind == :message}
          id={"#{@id}#{i}"}
          class={[
            "msg",
            "c#{colour(it.name)}",
            it.human && "human",
            it.name == @me && "mine",
            it.name == "GM" && not it.human && "gm"
          ]}
        >
          <div class="who">{it.name} <span :if={it.time} class="time">{it.time}</span></div>
          <div class="text">{it.text}</div>
        </div>
      <% end %>
      <div :if={@items == [] and @topic == ""} class="none">nothing said yet</div>
    </div>
    """
  end

  @doc "A name's colour, the same on every page (the classes `c0`…`c7` of chat.css)."
  def colour(name), do: :erlang.phash2(name, 8)

  # The person at this machine (before the page connects, the URL's key).
  defp local?(nil), do: true
  defp local?(invite), do: invite.name == "local"

  defp status(:connecting), do: "connecting…"

  defp status(:refused),
    do: "the URL needs the token the hub printed when it started, or a key it gave you (a key taken back opens nothing)"

  defp status(:none), do: "no kiri session (kiri --listen, or :Listen in kiri)"
  defp status(:bad_room), do: "a room's name is a plain name (the file .kiri/chat/<name>.md)"
  defp status(:no_room), do: "no such room: tools/kiri_chat.py makes one"
  defp status(:gone), do: "the kiri session has ended: reload the page"
  defp status(:live), do: ""
end
