defmodule KiriHubWeb.DocLive do
  @moduledoc """
  The documents' page (#172): `/doc?path=…` shows a Markdown file as HTML
  (`KiriHub.Docs`, MDEx with no raw HTML and no unsafe links), with its
  Mermaid blocks drawn in place by mermaid.js (strict, the window's
  `Mermaid` hook), and a `.mmd` file as its diagram; `/doc` lists the
  documents to pick from (those open in kiri, then `git ls-files`).

  What it shows is the buffer in kiri, unsaved changes included: when the
  session says the buffer's version moved, it is read again (`get_text`)
  and made again. The links in a document go to the hub's pages: another
  document here, any other file under kiri's directory in the editor. Its
  images under kiri's directory come from `/file` (#179,
  `KiriHubWeb.FileController`), as they are on the disk. The page only
  reads.
  """

  use KiriHubWeb, :live_view

  alias KiriHub.Docs
  alias KiriHub.Kiri.Session
  alias KiriHubWeb.Pick

  @list_max 5_000

  @impl true
  def mount(params, _session, socket) do
    # The kiri the page names (`?s=`, #153), else the one the hub puts first.
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        token: params["t"],
        pick: pick,
        state: :connecting,
        sock: nil,
        session: nil,
        cwd: "",
        path: params["path"],
        abs: nil,
        version: nil,
        parts: [],
        docs: [],
        filter: "",
        why: nil
      )
      |> KiriHubWeb.Title.put("docs", sock, params["path"])

    if connected?(socket) do
      t = get_connect_params(socket)["t"]

      case KiriHub.Invites.find(t) do
        nil -> {:ok, assign(socket, state: :refused)}
        _who -> {:ok, socket |> assign(token: t) |> open(sock)}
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
        st = Session.snapshot(session).state
        cwd = st["cwd"] || ""
        socket = assign(socket, sock: sock, session: session, cwd: cwd, state: :live)

        case socket.assigns.path do
          nil -> assign(socket, docs: docs(st, cwd))
          path -> show(socket, Path.expand(path, cwd))
        end

      [] ->
        assign(socket, state: :none)
    end
  end

  defp show(socket, abs) do
    if inside?(abs, socket.assigns.cwd), do: read(assign(socket, abs: abs)), else: assign(socket, state: :outside)
  end

  defp inside?(abs, cwd), do: abs == cwd or String.starts_with?(abs, String.trim_trailing(cwd, "/") <> "/")

  # The buffer's text now, made into the page's parts.
  defp read(socket) do
    %{session: session, abs: abs} = socket.assigns

    case Session.call(session, "get_text", %{path: abs}) do
      {:ok, %{"text" => text, "version" => v}} ->
        parts = Docs.parts(abs, text, &link(socket, &1), &image(socket, &1))
        assign(socket, parts: keyed(parts), version: v, why: nil)

      {:error, e} ->
        assign(socket, why: e["message"] || "kiri could not open it")
    end
  end

  # Each part with a key of its own (a diagram by its place and source).
  defp keyed(parts) do
    for {part, i} <- Enum.with_index(parts) do
      tag = :crypto.hash(:sha256, :erlang.term_to_binary(part)) |> Base.url_encode64(padding: false)
      {"p#{i}-" <> binary_part(tag, 0, 10), part}
    end
  end

  # A document's link: to another file under kiri's directory, the hub's
  # page for it, with this page's key; anything else as it is.
  defp link(socket, href) do
    with {rel, frag} <- local(socket, href) do
      %{token: token, pick: pick} = socket.assigns

      if Docs.doc?(rel),
        do: Pick.url("/doc", token, pick, path: rel) <> frag,
        else: Pick.url("/edit", token, pick, path: rel)
    end
  end

  # A document's image under kiri's directory: from the disk, with this
  # page's key.
  defp image(socket, src) do
    with {rel, _} <- local(socket, src), do: Pick.url("/file", socket.assigns.token, socket.assigns.pick, path: rel)
  end

  # A relative link's file under kiri's directory (relative to it) and its
  # fragment, or nil.
  defp local(socket, href) do
    %{abs: abs, cwd: cwd} = socket.assigns

    if href == "" or String.starts_with?(href, ["#", "/"]) or Regex.match?(~r/^[a-z][a-z0-9+.-]*:/i, href) do
      nil
    else
      {file, frag} =
        case String.split(href, "#", parts: 2) do
          [f, fr] -> {f, "#" <> fr}
          [f] -> {f, ""}
        end

      target = file |> URI.decode() |> Path.expand(Path.dirname(abs))
      if inside?(target, cwd), do: {Path.relative_to(target, cwd), frag}
    end
  end

  defp docs(st, cwd) do
    open = for %{"path" => p} <- st["buffers"] || [], is_binary(p), do: shown(p, cwd)

    tracked =
      case System.cmd("git", ["ls-files"], cd: cwd, stderr_to_stdout: true) do
        {out, 0} -> out |> String.split("\n", trim: true) |> Enum.take(@list_max)
        _ -> []
      end

    (open ++ tracked) |> Enum.filter(&Docs.doc?/1) |> Enum.uniq()
  end

  defp shown(path, cwd) do
    rel = Path.relative_to(Path.expand(path, cwd), cwd)
    if Path.type(rel) == :absolute, do: path, else: rel
  end

  @impl true
  def handle_event("filter", %{"q" => q}, socket), do: {:noreply, assign(socket, filter: q)}

  @impl true
  def handle_info({:kiri, _, {:changed, st}}, %{assigns: %{abs: abs, cwd: cwd}} = socket) when is_binary(abs) do
    moved =
      Enum.any?(st["buffers"] || [], fn b ->
        is_binary(b["path"]) and Path.expand(b["path"], cwd) == abs and b["version"] != socket.assigns.version
      end)

    {:noreply, if(moved, do: read(socket), else: socket)}
  end

  def handle_info({:kiri, _, :gone}, socket), do: {:noreply, assign(socket, state: :gone)}
  def handle_info({:kiri, _, _}, socket), do: {:noreply, socket}

  @impl true
  def render(assigns) do
    ~H"""
    <header>
      <.nav token={@token} pick={@pick} here={:docs} />
      <span :if={@path}>
        · <b id="docpath">{@path}</b>
        <a href={Pick.url("/edit", @token, @pick, path: @path)}>edit</a>
      </span>
      <div id="status">{@why || status(@state)}</div>
    </header>
    <article :if={@abs} id="doc" class="doc">
      <%= for {key, part} <- @parts do %>
        <%= case part do %>
          <% {:html, html} -> %>
            <div id={key} class="mdpart">{raw(html)}</div>
          <% {:mermaid, src} -> %>
            <div id={key} class="diagram" phx-hook="Mermaid" data-src={src}>
              <div id={key <> "-o"} phx-update="ignore"></div>
            </div>
        <% end %>
      <% end %>
    </article>
    <div :if={@state == :live and @path == nil} id="files">
      <form id="filter" phx-change="filter" phx-submit="filter">
        <input name="q" value={@filter} placeholder="filter" autocomplete="off" phx-debounce="100" />
      </form>
      <div :if={@docs == []} class="none">no Markdown or Mermaid files</div>
      <ul>
        <li :for={f <- shown_docs(@docs, @filter)}>
          <a href={Pick.url("/doc", @token, @pick, path: f)}>{f}</a>
        </li>
      </ul>
    </div>
    """
  end

  defp shown_docs(docs, ""), do: Enum.take(docs, 500)

  defp shown_docs(docs, q) do
    q = String.downcase(q)
    docs |> Enum.filter(&String.contains?(String.downcase(&1), q)) |> Enum.take(500)
  end

  defp status(:connecting), do: "connecting…"

  defp status(:refused),
    do: "the URL needs the token the hub printed when it started, or a key it gave you (one taken back no longer opens)"

  defp status(:none), do: "no kiri session (kiri --listen, or :Listen in kiri)"
  defp status(:outside), do: "only the files under kiri's directory are shown here"
  defp status(:gone), do: "the kiri session has ended: reload the page"
  defp status(:live), do: ""
end
