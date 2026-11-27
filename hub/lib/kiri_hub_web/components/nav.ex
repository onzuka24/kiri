defmodule KiriHubWeb.Nav do
  @moduledoc """
  The hub's pages, in the same row at the top of each (#172): the window
  (what is going on now), the fog, the documents, the files to edit and the
  chat rooms. Every link carries the page's own key (`token`), never this
  machine's (#161).
  """

  use Phoenix.Component

  @pages [
    {:window, "now", "/"},
    {:fog, "fog", "/fog"},
    {:docs, "docs", "/doc"},
    {:files, "files", "/edit"},
    {:chat, "chat", "/chat"}
  ]

  attr :token, :string, required: true
  attr :here, :atom, default: nil

  def nav(assigns) do
    assigns = assign(assigns, :pages, @pages)

    ~H"""
    <nav class="pages">
      <b>kiri hub</b>
      <%= for {page, label, path} <- @pages do %>
        <a :if={page != @here} href={path <> "?" <> URI.encode_query(t: @token || "")}>{label}</a>
        <b :if={page == @here} class="here">{label}</b>
      <% end %>
    </nav>
    """
  end
end
