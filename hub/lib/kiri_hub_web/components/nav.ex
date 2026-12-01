defmodule KiriHubWeb.Nav do
  @moduledoc """
  The hub's pages, in the same row at the top of each (#172): the window
  (what is going on now), the fog, the documents, the files to edit, the
  chat rooms and the desk of panels (#192), and the page of every kiri the
  hub follows (#153). Every link
  carries the page's own key (`token`), never this machine's (#161), and
  the session the page shows (`pick`, `KiriHubWeb.Pick`).
  """

  use Phoenix.Component

  @pages [
    {:window, "now", "/"},
    {:fog, "fog", "/fog"},
    {:docs, "docs", "/doc"},
    {:files, "files", "/edit"},
    {:chat, "chat", "/chat"},
    {:desk, "desk", "/desk"}
  ]

  attr :token, :string, required: true
  attr :pick, :string, default: nil
  attr :here, :atom, default: nil

  def nav(assigns) do
    assigns = assign(assigns, :pages, @pages)

    ~H"""
    <nav class="pages">
      <b>kiri hub</b>
      <%= for {page, label, path} <- @pages do %>
        <a :if={page != @here} href={KiriHubWeb.Pick.url(path, @token, @pick)}>{label}</a>
        <b :if={page == @here} class="here">{label}</b>
      <% end %>
      <a :if={@here != :all} href={KiriHubWeb.Pick.url("/all", @token, nil)}>all</a>
      <b :if={@here == :all} class="here">all</b>
    </nav>
    """
  end
end
