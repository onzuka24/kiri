defmodule KiriHub do
  @moduledoc """
  The hub (#7): the place for the programs outside kiri, and what hands out
  what happens in a kiri session to them, to browsers and to other tools.
  kiri works the same without it.
  """

  @mermaid_cdn "https://cdn.jsdelivr.net/npm/mermaid@11.4.1/dist/mermaid.min.js"

  @doc "The token the window's URL must carry (`?t=`), made at each start (config/runtime.exs)."
  def token, do: Application.fetch_env!(:kiri_hub, :token)

  @doc "The window's URL."
  def url do
    port = KiriHubWeb.Endpoint.config(:http)[:port]
    "http://127.0.0.1:#{port}/?t=#{token()}"
  end

  @doc "mermaid.js on the CDN, at a pinned version (as `tools/kiri_view.py` had it)."
  def mermaid_cdn, do: @mermaid_cdn

  @doc "A local mermaid.min.js to use instead of the CDN (`KIRI_HUB_MERMAID`), or nil."
  def mermaid_file, do: Application.get_env(:kiri_hub, :mermaid)
end
