defmodule KiriHubWeb.TermLive do
  @moduledoc """
  A terminal in a panel of the desk (#192), as a LiveView of its own in the
  desk's page (`live_render`): the hook (assets/js/desk.js, xterm.js) asks
  for what `KiriHub.Term` kept (`attach`: a page that comes back sees the
  screen as it is), draws what comes after it, and sends what is typed and
  the panel's size. Only the person at this machine (the `local` key) has
  terminals: from one, anything runs. What is pushed to the hook is named
  for the panel (`out:<id>`): a page's pushed events go to every hook of the
  page, the other panels' too.

  Nothing of it is logged (#241): an event is what is typed, passwords too.
  """

  use KiriHubWeb, {:live_view, log: false}

  alias KiriHub.Term

  @impl true
  def mount(:not_mounted_at_router, %{"socket" => sock, "id" => id, "token" => t}, socket) do
    socket = assign(socket, sock: sock, id: id, token: t, running: true, code: nil)

    cond do
      not local?(t) ->
        {:ok, assign(socket, running: false, code: :refused)}

      connected?(socket) ->
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Term.topic(sock, id))
        {:ok, socket}

      true ->
        {:ok, socket}
    end
  end

  defp local?(t), do: match?(%{name: "local"}, KiriHub.Invites.find(t))

  @impl true
  def handle_event("attach", _, socket) do
    case local?(socket.assigns.token) && Term.attach(socket.assigns.sock, socket.assigns.id) do
      {:ok, out, at, running} ->
        socket = assign(socket, running: running, code: if(running, do: nil, else: socket.assigns.code || "?"))
        {:reply, %{d: Base.encode64(out), e: at}, socket}

      _ ->
        {:reply, %{d: "", e: 0}, assign(socket, running: false, code: socket.assigns.code || :gone)}
    end
  end

  def handle_event("input", %{"d" => d}, socket) when is_binary(d) do
    if socket.assigns.running and local?(socket.assigns.token) do
      Term.input(socket.assigns.sock, socket.assigns.id, d)
      # The person typed in a desk's terminal (#255): the task manager follows.
      KiriHub.Tasks.operated(socket.assigns.sock)
    end

    {:noreply, socket}
  end

  def handle_event("resize", %{"cols" => c, "rows" => r}, socket) when is_integer(c) and is_integer(r) do
    if local?(socket.assigns.token), do: Term.resize(socket.assigns.sock, socket.assigns.id, c, r)
    {:noreply, socket}
  end

  def handle_event(_, _, socket), do: {:noreply, socket}

  @impl true
  def handle_info({:term, _, {:out, data, at}}, socket),
    do: {:noreply, push_event(socket, "out:" <> socket.assigns.id, %{d: Base.encode64(data), e: at})}

  def handle_info({:term, _, {:exit, code}}, socket), do: {:noreply, assign(socket, running: false, code: code)}
  def handle_info(_, socket), do: {:noreply, socket}

  @impl true
  def render(assigns) do
    ~H"""
    <div class="termwrap">
      <div id={"term-" <> @id} class="term" phx-hook="Term" phx-update="ignore" data-id={@id}></div>
      <div :if={not @running} class="termend">{ended(@code)}</div>
    </div>
    """
  end

  defp ended(:refused), do: "only the person at this machine (the hub's own key) has terminals"
  defp ended(:gone), do: "this terminal is gone"
  defp ended(code), do: "the command ended (#{code}): close the panel, or add another"
end
