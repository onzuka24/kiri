defmodule KiriHubWeb.ViewLive do
  @moduledoc """
  The window (#149), the hub's top page since #172: what is going on now.
  First what waits for the person (a Claude Code session asking to allow
  something, or done and waiting for a reply, #104; buffers unsaved and
  files changed outside, the notices of kiri's `:Toggles`, #43), then the
  deep fog, the agents connected now, what each lookout reports, and the
  files changed since they were last saved (each diff closed until opened;
  its lines open the editor there, #160). The fog map is the fog's page
  (`KiriHubWeb.FogLive`, #173) and the diagrams the documents' page
  (`KiriHubWeb.DocLive`); `KiriHubWeb.Nav` links them all.

  It shows the kiri the page names (`?s=`, #153), else the one the hub puts
  first (`KiriHubWeb.Pick`), and the next one when that one ends. What it shows comes made from `KiriHub.View`,
  one for every page, so more pages cost kiri nothing more. Files' contents
  go into the page as text only.

  The person at this machine (the key the hub printed, `local`) also gives
  the keys for other machines here (#154, #161): a name and whether it may
  write make a key, whose URL is shown once on that page; the people with a
  key are listed (never their keys) and can be taken back. Anyone else's
  page has none of it, and its events are refused.

  In the desk's status panel (#192, `live_render`, `embed`) it is the same
  page without its bar and keys: an agent or a lookout, by name or state,
  brings its own panel to the front (`KiriHub.Desk.goto/2`, by the cell,
  when it is the desk's, `place` `desk`, and the desk has a panel of that
  cell; an agent of the Ghostty grid's cell of the same name is not), and a file, a lookout's report
  or a line of a diff opens in an editor's panel there (`KiriHub.Desk.edit/3`).
  """

  use KiriHubWeb, :live_view

  alias KiriHub.Kiri.Session
  alias KiriHub.View
  alias KiriHubWeb.Pick

  @impl true
  def mount(:not_mounted_at_router, %{"embed" => id} = session, socket) do
    mount(%{"t" => session["token"], "s" => session["pick"]}, session, assign(socket, embed: id))
  end

  def mount(params, _session, socket) do
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        embed: socket.assigns[:embed],
        # The cells of the desk's panels, when in one (#192).
        cells: MapSet.new(),
        # The page's own key, for its links (#161: never this machine's).
        token: params["t"],
        pick: pick,
        state: :connecting,
        sock: nil,
        cwd: "",
        files: %{},
        list: [],
        agents: [],
        agents_at: 0,
        fog: %{"deepfog" => false, "files" => []},
        notices: [],
        now: now(),
        local: false,
        people: [],
        made: nil,
        key_error: nil
      )

    socket = KiriHubWeb.Title.put(socket, "now", sock)

    cond do
      not connected?(socket) ->
        {:ok, socket}

      not token?(given(socket, params)) ->
        {:ok, assign(socket, state: :refused)}

      true ->
        socket = assign(socket, token: given(socket, params))
        socket = if local?(socket) and !socket.assigns.embed, do: keys(socket), else: socket
        Phoenix.PubSub.subscribe(KiriHub.PubSub, "kiri:sessions")
        :timer.send_interval(1_000, :tick)
        {:ok, follow(socket, sock)}
    end
  end

  # The person at this machine's key, or one it gave (#154).
  defp token?(t), do: KiriHub.Invites.find(t) != nil

  # The key the page came with (a desk's panel: the one the desk gave).
  defp given(%{assigns: %{embed: id}}, params) when is_binary(id), do: params["t"]
  defp given(socket, _), do: get_connect_params(socket)["t"]

  # The page of the person at this machine, who gives the keys (asked
  # again at each event: never from what the page sends).
  defp local?(socket), do: match?(%{name: "local"}, KiriHub.Invites.find(socket.assigns.token))

  defp keys(socket) do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, KiriHub.Invites.topic())
    assign(socket, local: true, people: others(KiriHub.Invites.list()))
  end

  defp others(list), do: Enum.reject(list, &(&1.name == "local"))

  # The key just made stops showing once it is taken back.
  defp unless_named(%{name: name}, name), do: nil
  defp unless_named(made, _), do: made

  defp follow(socket, nil), do: assign(socket, state: :none, sock: nil) |> KiriHubWeb.Title.put("now", nil)

  defp follow(socket, sock) do
    if old = socket.assigns.sock do
      Phoenix.PubSub.unsubscribe(KiriHub.PubSub, View.topic(old))
      Phoenix.PubSub.unsubscribe(KiriHub.PubSub, Session.topic(old))
    end

    Phoenix.PubSub.subscribe(KiriHub.PubSub, View.topic(sock))
    # kiri's notices (`toggled`, #43) come from the session itself.
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(sock))
    socket = assign(socket, notices: notices(sock))

    case View.join(sock) do
      nil ->
        assign(socket, state: :none, sock: nil)

      snap ->
        socket
        |> assign(state: :live, sock: sock, cwd: snap.cwd, files: %{}, fog: snap.fog)
        |> KiriHubWeb.Title.put("now", sock)
        |> agents(snap.agents)
        |> files(snap.order, snap.files)
        |> desk(sock)
    end
  end

  # In a desk's panel: which cells have panels.
  defp desk(%{assigns: %{embed: id}} = socket, sock) when is_binary(id) do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, KiriHub.Desk.topic(sock))
    cells(socket, KiriHub.Desk.join(sock) || [])
  end

  defp desk(socket, _), do: socket

  defp cells(socket, panels), do: assign(socket, cells: MapSet.new(for p <- panels, p.cell, do: p.cell))

  @impl true
  def handle_info({:view, sock, event}, %{assigns: %{sock: sock}} = socket) do
    {:noreply,
     case event do
       {:files, _now, order, records} -> files(socket, order, records)
       {:agents, list} -> agents(socket, list)
       {:fog, fog} -> assign(socket, fog: fog)
       :gone -> assign(socket, state: :gone)
     end}
  end

  def handle_info({:view, _, _}, socket), do: {:noreply, socket}

  # A kiri that has come: followed when the page shows none now and it is
  # the page's (another kiri coming does not take a page away, #153).
  def handle_info({:session, :up, sock}, socket) do
    if socket.assigns.state != :live and Pick.mine?(socket.assigns.pick, sock),
      do: {:noreply, follow(socket, sock)},
      else: {:noreply, socket}
  end

  def handle_info({:session, :down, sock}, %{assigns: %{sock: sock}} = socket),
    do: {:noreply, assign(socket, state: :gone)}

  def handle_info({:session, _, _}, socket), do: {:noreply, socket}
  def handle_info(:tick, socket), do: {:noreply, assign(socket, now: now())}

  def handle_info({:kiri, sock, {:toggled, params}}, %{assigns: %{sock: sock}} = socket),
    do: {:noreply, assign(socket, notices: params["notices"] || socket.assigns.notices)}

  def handle_info({:kiri, _, _}, socket), do: {:noreply, socket}
  def handle_info({:invites, list}, socket), do: {:noreply, assign(socket, people: others(list))}
  def handle_info({:desk, panels}, socket), do: {:noreply, cells(socket, panels)}
  def handle_info({:desk_focus, _}, socket), do: {:noreply, socket}

  # In a desk's panel (#192): an agent's or a lookout's panel to the front;
  # a file in an editor's panel, at a line.
  @impl true
  def handle_event("goto", %{"cell" => cell}, %{assigns: %{embed: id, sock: sock}} = socket)
      when is_binary(id) and is_binary(sock) do
    KiriHub.Desk.goto(sock, cell)
    {:noreply, socket}
  end

  def handle_event("edit", %{"path" => path} = params, %{assigns: %{embed: id, sock: sock}} = socket)
      when is_binary(id) and is_binary(sock) do
    line =
      case Integer.parse(to_string(params["line"])) do
        {n, ""} -> n
        _ -> nil
      end

    KiriHub.Desk.edit(sock, KiriHub.shown(socket.assigns.cwd, path), line)
    {:noreply, socket}
  end

  @impl true
  def handle_event("invite", %{"name" => name} = params, socket) do
    if local?(socket) do
      write = params["write"] in ["true", "on"]

      case KiriHub.Invites.create(String.trim(name), write) do
        {:ok, key} ->
          made = %{name: String.trim(name), write: write, url: KiriHub.url(key)}
          {:noreply, assign(socket, made: made, key_error: nil)}

        {:error, m} ->
          {:noreply, assign(socket, made: nil, key_error: m)}
      end
    else
      {:noreply, socket}
    end
  end

  def handle_event("revoke", %{"name" => name}, socket) do
    if local?(socket) do
      case KiriHub.Invites.revoke(name) do
        :ok -> {:noreply, assign(socket, key_error: nil, made: unless_named(socket.assigns.made, name))}
        {:error, m} -> {:noreply, assign(socket, key_error: m)}
      end
    else
      {:noreply, socket}
    end
  end

  # Each with its file as shown: relative to kiri's directory.
  defp agents(socket, list) do
    cwd = socket.assigns.cwd
    list = for a <- list, do: Map.put(a, "shown", is_binary(a["file"]) && KiriHub.shown(cwd, a["file"]))
    assign(socket, agents: list, agents_at: now())
  end

  # What waits for the person in kiri now (unsaved buffers, files changed
  # outside), as `:Toggles` counts it.
  defp notices(sock) do
    case Session.call(Session.via(sock), "toggles") do
      {:ok, %{"notices" => list}} -> list
      _ -> []
    end
  catch
    :exit, _ -> []
  end

  defp files(socket, order, records) do
    files = Enum.reduce(records, socket.assigns.files, fn r, acc -> Map.put(acc, r.path, prep(r)) end)
    files = Map.take(files, order)
    list = for p <- order, f = files[p], do: f
    assign(socket, files: files, list: list)
  end

  # What the page needs of a record, made once when it comes.
  defp prep(r) do
    lines = diff_lines(r.diff)

    Map.merge(r, %{
      key: key(r.path),
      diff_lines: lines,
      added: Enum.count(lines, &(elem(&1, 0) == "add")),
      removed: Enum.count(lines, &(elem(&1, 0) == "del"))
    })
  end

  # The editor's page (#159) for one file, with the page's own key.
  defp edit_url(token, pick, path), do: Pick.url("/edit", token, pick, path: path)

  # At a line (from 1, #160): a line of a diff opens the editor there.
  defp edit_url(token, pick, path, line), do: Pick.url("/edit", token, pick, path: path, line: line)

  defp key(name), do: Base.url_encode64(:crypto.hash(:sha256, name), padding: false) |> binary_part(0, 16)

  defp diff_lines(""), do: []

  # Each line of a unified diff: its class, its text, and the line of the
  # file now it stands at (#160: a hunk's first line, an added or kept line
  # itself, a removed line where it was), or nil for the file headers.
  defp diff_lines(diff) do
    {lines, _} =
      Enum.map_reduce(String.split(diff, "\n"), nil, fn line, at ->
        cond do
          String.starts_with?(line, "@@") ->
            start = hunk_start(line)
            {{"hunk", line, start}, start}

          String.starts_with?(line, "+++") or String.starts_with?(line, "---") ->
            {{nil, line, nil}, at}

          at == nil ->
            {{nil, line, nil}, at}

          String.starts_with?(line, "+") ->
            {{"add", line, at}, at + 1}

          String.starts_with?(line, "-") ->
            {{"del", line, at}, at}

          true ->
            {{nil, line, at}, at + 1}
        end
      end)

    for {class, line, at} <- lines, do: {class, line <> "\n", at}
  end

  # `@@ -a,b +c,d @@`: c (an empty side's c is the line before, so at least 1).
  defp hunk_start(line) do
    case Regex.run(~r/^@@ -\d+(?:,\d+)? \+(\d+)/, line) do
      [_, c] -> max(String.to_integer(c), 1)
      _ -> nil
    end
  end

  # In a desk's panel (#192): the page without its bar and keys; names,
  # states and files bring their panels to the front.
  @impl true
  def render(%{embed: id} = assigns) when is_binary(id) do
    ~H"""
    <div class="vpanel">
      <div :if={@state != :live} class="idle">{status(@state)}</div>
      <section class="vnow">
        <div :for={n <- notes(@agents)} class="vnote">{n}</div>
        <div :if={waiting(@agents) != [] or open_notices(@notices) != []} class="vwaiting">
          <b>waiting for you:</b>
          <.goto :for={a <- waiting(@agents)} cell={a["cell"]} place={a["place"]} cells={@cells} class="waiting">
            {who(a)}: {if a["state"] == "permission", do: "allow?", else: "your turn"}
          </.goto>
          <span :for={n <- open_notices(@notices)} class="notice">{n["label"]}: {n["count"]}</span>
        </div>
        <div>
          deep fog <span class={["fogbadge", @fog["deepfog"] && "on"]}>{if @fog["deepfog"], do: "on", else: "off"}</span>
          <span :for={f <- fog_files(@fog)}>
            <.file path={f["path"]} /> +{f["added"]} −{f["removed"]}
          </span>
        </div>
        <div class="vagents">
          <span>{agents_head(@agents)}</span>
          <span :for={a <- by_cell(Enum.filter(@agents, &(&1["role"] == "agent")))} class="agent">
            <.goto cell={a["cell"]} place={a["place"]} cells={@cells}>
              <b :if={a["cell"]} class="cell">{a["cell"]}</b> {who(a)}{if a["fog"], do: " [fog]"}
            </.goto>
            <.file :if={a["file"]} path={a["file"]} label={a["shown"]} /><span :if={a["idle_s"]} class="idle"> {idle(
              a,
              @agents_at,
              @now
            )}s</span>
            <.goto :if={a["state"]} cell={a["cell"]} place={a["place"]} cells={@cells} class={state_class(a["state"])}>
              {state_label(a["state"])}
            </.goto>
          </span>
          <span :if={viewers(@agents) > 0} class="idle">{plural(viewers(@agents), "viewer")}</span>
        </div>
        <div class="vlookouts">
          <div :for={g <- Enum.filter(@agents, &KiriHub.lookout?/1)}>
            <.goto cell={g["cell"]} place={g["place"]} cells={@cells}>
              <b>lookout {g["name"] || "#" <> to_string(g["connection"])}:</b>
            </.goto>
            <span class="idle">{found(g["report"])}</span>
            <div :for={it <- g["report"] || []} class={it["severity"]}>
              <.file :if={it["path"]} path={it["path"]} line={it["line"]} label={at(it)} />{it["severity"]}: {it["text"]}
            </div>
          </div>
          <div :if={lookout_hint(@agents, @cells)} class="idle lookouthint">{lookout_hint(@agents, @cells)}</div>
        </div>
      </section>
      <h2>changes since saved</h2>
      <div class="vdiffs">
        <div :if={Enum.all?(@list, &(&1.diff == ""))} class="none">no changes</div>
        <details
          :for={f <- @list}
          :if={f.diff != ""}
          :key={f.path}
          id={"panel-" <> @embed <> "-diff-" <> f.key}
          phx-mounted={JS.ignore_attributes(["open"])}
        >
          <summary>
            {f.path} <span class="add">+{f.added}</span> <span class="del">−{f.removed}</span>
            <.file path={f.path} label="edit" />
          </summary>
          <pre><%= for {class, line, at} <- f.diff_lines do %><span
            :if={at}
            class={["goto", class]}
            phx-click="edit"
            phx-value-path={f.path}
            phx-value-line={at}
          >{line}</span><span :if={!at} class={class}>{line}</span><% end %></pre>
        </details>
      </div>
    </div>
    """
  end

  def render(assigns) do
    ~H"""
    <header>
      <.nav token={@token} pick={@pick} here={:window} />
      <span id="cwd" class="idle">{@cwd}</span>
      <div id="status">{status(@state)}</div>
    </header>
    <section id="now">
      <div :for={n <- notes(@agents)} class="vnote">{n}</div>
      <div :if={waiting(@agents) != [] or open_notices(@notices) != []} id="waiting">
        <b>waiting for you:</b>
        <span :for={a <- waiting(@agents)} class="waiting">
          {who(a)}: {if a["state"] == "permission", do: "allow?", else: "your turn"}
        </span>
        <span :for={n <- open_notices(@notices)} class="notice">{n["label"]}: {n["count"]}</span>
      </div>
      <div id="fogline">
        deep fog <span id="fogbadge" class={@fog["deepfog"] && "on"}>{if @fog["deepfog"], do: "on", else: "off"}</span>
        <span id="fogfiles">
          <span :for={f <- fog_files(@fog)}>
            <a href={edit_url(@token, @pick, f["path"])}>{f["path"]}</a> +{f["added"]} −{f["removed"]}
          </span>
        </span>
      </div>
      <div id="agents">
        <span>{agents_head(@agents)}</span>
        <span :for={a <- Enum.filter(@agents, &(&1["role"] == "agent"))} class="agent">
          {who(a)}{if a["fog"], do: " [fog]"} <a :if={a["file"]} href={edit_url(@token, @pick, a["file"])}>{a["shown"]}</a><span
            :if={a["idle_s"]}
            class="idle"
          > {idle(a, @agents_at, @now)}s</span><span :if={a["state"] == "working"} class="idle"> at work</span><span :if={
            a["state"] not in [nil, "working"]
          }> <span class="waiting">{if a["state"] == "permission", do: "allow?", else: "your turn"}</span></span>
        </span>
        <span :if={viewers(@agents) > 0} class="idle">{plural(viewers(@agents), "viewer")}</span>
      </div>
      <div id="lookouts">
        <div :for={g <- Enum.filter(@agents, &KiriHub.lookout?/1)}>
          <b>lookout {g["name"] || "#" <> to_string(g["connection"])}: </b><span class="idle">{found(g["report"])}</span>
          <div :for={it <- g["report"] || []} class={it["severity"]}>{at(it)}{it["severity"]}: {it["text"]}</div>
        </div>
        <div :if={lookout_hint(@agents, @cells)} class="idle lookouthint">{lookout_hint(@agents, @cells)}</div>
      </div>
      <details :if={@local} id="keys" phx-mounted={JS.ignore_attributes(["open"])}>
        <summary>keys for other machines ({length(@people)})</summary>
        <form id="invite" phx-submit="invite">
          name <input name="name" size="14" autocomplete="off" placeholder="hana" required />
          <label><input type="checkbox" name="write" value="true" /> may write</label>
          <button type="submit" class="switch">make a key</button>
        </form>
        <div :if={@key_error} class="waiting">{@key_error}</div>
        <div :if={@made} id="made" phx-hook="Copy">
          {@made.name}'s key ({if @made.write, do: "may write", else: "sees only"}), shown only now:
          <input readonly value={@made.url} size="60" />
          <button type="button" class="switch">copy</button>
          <div class="idle">
            {@made.name} opens it after <code>ssh -N -L {KiriHub.port()}:127.0.0.1:{KiriHub.port()} &lt;this machine&gt;</code>
          </div>
        </div>
        <div :for={p <- @people} class="person">
          {p.name} <span class="idle">{if p.write, do: "may write", else: "sees only"}</span>
          <button type="button" class="switch" phx-click="revoke" phx-value-name={p.name}>take back</button>
        </div>
      </details>
    </section>
    <h2>changes since saved</h2>
    <div id="diffs">
      <div :if={Enum.all?(@list, &(&1.diff == ""))} class="none">no changes</div>
      <details
        :for={f <- @list}
        :if={f.diff != ""}
        :key={f.path}
        id={"diff-" <> f.key}
        phx-mounted={JS.ignore_attributes(["open"])}
      >
        <summary>
          {f.path} <span class="add">+{f.added}</span> <span class="del">−{f.removed}</span>
          <a href={edit_url(@token, @pick, f.path)}>edit</a>
        </summary>
        <pre><%= for {class, line, at} <- f.diff_lines do %><a
          :if={at}
          class={class}
          href={edit_url(@token, @pick, f.path, at)}
        >{line}</a><span :if={!at} class={class}>{line}</span><% end %></pre>
      </details>
    </div>
    """
  end

  attr :cell, :string, default: nil
  attr :place, :string, default: nil
  attr :cells, :any, required: true
  attr :class, :any, default: nil
  slot :inner_block, required: true

  # A name or a state that brings its panel to the front (#192), when it is
  # an agent of the desk (`place`, from `KIRI_PLACE`: one of the Ghostty
  # grid's cells has the same name) and the desk has a panel of its cell;
  # else only the text.
  defp goto(assigns) do
    here = assigns.place == "desk" and assigns.cell != nil and MapSet.member?(assigns.cells, assigns.cell)
    assigns = assign(assigns, :here, here)

    ~H"""
    <button
      :if={@here}
      type="button"
      class={["goto", @class]}
      phx-click="goto"
      phx-value-cell={@cell}
      title={"to the panel of " <> @cell}
    >{render_slot(@inner_block)}</button><span :if={!@here} class={@class}>{render_slot(@inner_block)}</span>
    """
  end

  attr :path, :string, required: true
  attr :line, :any, default: nil
  attr :label, :string, default: nil

  # A file that opens in an editor's panel (#192), at a line.
  defp file(assigns) do
    ~H"""
    <button type="button" class="goto" phx-click="edit" phx-value-path={@path} phx-value-line={@line}>{@label ||
        @path}</button>
    """
  end

  # In the order of their cells, as the desk has them (a number in its
  # order, else by name, none last), as `kiri --status` orders them.
  defp by_cell(agents) do
    Enum.sort_by(agents, fn a ->
      cell = a["cell"]

      case is_binary(cell) && Integer.parse(cell) do
        {n, ""} -> {0, n, ""}
        _ when is_binary(cell) -> {1, 0, cell}
        _ -> {2, 0, ""}
      end
    end)
  end

  defp state_label("working"), do: "at work"
  defp state_label("permission"), do: "allow?"
  defp state_label(_), do: "your turn"

  defp state_class("working"), do: "idle"
  defp state_class(_), do: "waiting"

  # The Claude Code sessions waiting for the person (#104).
  defp waiting(agents), do: Enum.filter(agents, &(&1["state"] in ["permission", "reply"]))

  # The connections' notes (#256; the hub's is the task of this kiri's
  # project), first, as `kiri --status` draws them.
  defp notes(agents), do: for(%{"note" => n} <- agents, is_binary(n) and n != "", do: n)

  # kiri's notices with something to count (#43).
  defp open_notices(notices), do: Enum.filter(notices, &((&1["count"] || 0) > 0))

  # The files changed in the deep fog, each a link to the editor (#160).
  defp fog_files(%{"deepfog" => true, "files" => files}), do: Enum.filter(files, &is_binary(&1["path"]))
  defp fog_files(_), do: []

  defp agents_head(agents) do
    case Enum.count(agents, &(&1["role"] == "agent")) do
      0 -> "no agents"
      n -> plural(n, "agent") <> ":"
    end
  end

  defp viewers(agents), do: Enum.count(agents, &(&1["role"] == "viewer"))

  defp plural(1, word), do: "1 #{word}"
  defp plural(n, word), do: "#{n} #{word}s"

  # A Claude Code session whose bridge has not connected has no connection (#104).
  defp who(%{"name" => name}) when is_binary(name), do: name
  defp who(%{"connection" => nil} = a), do: "#{a["agent"] || "claude"} #{a["cell"] || a["agent_pid"]}"
  defp who(a), do: "##{a["connection"]}"

  defp idle(a, at, now), do: round(a["idle_s"] + (now - at) / 1000)

  # For someone new to the lookout (#102): how to have one, and that it
  # looks only when asked. Nothing once one has told something. A lookout
  # comes in `agents` as one only once its bridge connects, at its first
  # tool, so before that it is the desk's panel of the cell `L` or the
  # session its hooks told of in that cell.
  defp lookout_hint(agents, cells) do
    lookouts = Enum.filter(agents, &KiriHub.lookout?/1)
    there = lookouts != [] or MapSet.member?(cells, "L") or Enum.any?(agents, &(&1["cell"] == "L"))

    cond do
      not there ->
        "no lookout: one reads what is written now and tells what does not fit (+ lookout on the desk adds one)"

      Enum.all?(lookouts, &((&1["report"] || []) == [])) ->
        "a lookout looks when asked: the buttons on its panel on the desk, or type to it in its terminal"

      true ->
        nil
    end
  end

  defp found(items) when is_list(items) and items != [], do: "#{length(items)} found"

  defp found(_), do: "nothing found"

  defp at(%{"path" => path} = it) when is_binary(path) do
    line = if it["line"], do: ":#{it["line"]}" <> if(it["col"], do: ":#{it["col"]}", else: ""), else: ""
    path <> line <> " "
  end

  defp at(_), do: ""

  defp status(:connecting), do: "connecting…"

  defp status(:refused),
    do: "the URL needs the token the hub printed when it started, or a key it gave you (one taken back no longer opens)"

  defp status(:none), do: "no kiri session: waiting for one (kiri --listen, or :Listen)"
  defp status(:gone), do: "the kiri session has ended: waiting for the next one"
  defp status(:live), do: ""

  defp now, do: System.os_time(:millisecond)
end
