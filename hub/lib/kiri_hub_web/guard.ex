defmodule KiriHubWeb.Guard do
  @moduledoc """
  What keeps the window (#149) to the people it is meant for: the person at
  this machine, and those given a key (#154, `KiriHub.Invites`), who come
  through `ssh -L` (the hub listens on 127.0.0.1 only). The page streams
  the files' contents, and whoever reaches kiri could do anything with it:

  - `local_only/2` (the endpoint, before anything): only the Host
    `127.0.0.1` or `localhost`, so that a page of another site cannot reach
    the hub through DNS rebinding. The LiveView socket checks the Origin.
    A page forwarded by `ssh -L` is at localhost too.
  - `token/2` (the page): a key of `KiriHub.Invites` must be in the URL
    (`?t=`); the page has its person as `@invite`. The LiveView socket
    needs a session signed by that page, and `KiriHubWeb.ViewLive` checks
    the key again. The peer's address tells nothing about who it is (a
    page through `ssh -L` comes from 127.0.0.1 as well): whether someone
    may write is the key's (`write`, #161).
  - `headers/2` (the page): a Content-Security-Policy that runs only the
    page's own scripts (by a nonce made for each page, `@nonce`) and
    mermaid.js, and loads images from the hub alone (`/file`, #179),
    `Referrer-Policy: no-referrer` (the token is in the URL), no caching,
    no framing.
  """

  import Plug.Conn

  @hosts ~w(127.0.0.1 localhost)

  def local_only(conn, _opts) do
    if conn.host in @hosts, do: conn, else: refuse(conn, "only 127.0.0.1 or localhost")
  end

  def token(conn, _opts) do
    conn = fetch_query_params(conn)
    given = conn.query_params["t"]

    case KiriHub.Invites.find(given) do
      nil -> refuse(conn, "the URL needs the token the hub printed when it started, or a key it gave you")
      who -> assign(conn, :invite, who)
    end
  end

  def headers(conn, _opts) do
    nonce = Base.url_encode64(:crypto.strong_rand_bytes(16), padding: false)
    ws = "ws://#{conn.host}:#{conn.port}"

    csp =
      Enum.join(
        [
          "default-src 'none'",
          "script-src 'nonce-#{nonce}' #{mermaid_source()}",
          # mermaid's SVG carries its own <style>.
          "style-src 'self' 'unsafe-inline'",
          # The documents' images come from /file (#179).
          "img-src 'self' data:",
          "font-src data:",
          "connect-src 'self' #{ws}",
          # The desk's web panels (#225): apps on this machine only.
          "frame-src http://localhost:* http://127.0.0.1:* https://localhost:* https://127.0.0.1:*",
          "base-uri 'none'",
          "form-action 'none'",
          "frame-ancestors 'none'"
        ],
        "; "
      )

    conn
    |> assign(:nonce, nonce)
    |> put_resp_header("content-security-policy", csp)
    |> put_resp_header("referrer-policy", "no-referrer")
    |> put_resp_header("x-content-type-options", "nosniff")
    |> put_resp_header("cache-control", "no-store")
  end

  @doc "Where the page loads mermaid.js from: `KIRI_HUB_MERMAID` (a local file) or the CDN, at a pinned version."
  def mermaid_url, do: if(KiriHub.mermaid_file(), do: "/assets/mermaid.js", else: KiriHub.mermaid_cdn())

  defp mermaid_source, do: if(KiriHub.mermaid_file(), do: "'self'", else: KiriHub.mermaid_cdn())

  @doc "Serves `KIRI_HUB_MERMAID` at /assets/mermaid.js (the endpoint)."
  def mermaid(%{request_path: "/assets/mermaid.js"} = conn, _opts) do
    case KiriHub.mermaid_file() do
      nil ->
        conn

      file ->
        conn
        |> put_resp_content_type("text/javascript")
        |> put_resp_header("x-content-type-options", "nosniff")
        |> send_file(200, file)
        |> halt()
    end
  end

  def mermaid(conn, _opts), do: conn

  defp refuse(conn, text) do
    conn
    |> put_resp_content_type("text/plain")
    |> send_resp(403, text <> "\n")
    |> halt()
  end
end
