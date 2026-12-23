defmodule KiriHubWeb.Endpoint do
  use Phoenix.Endpoint, otp_app: :kiri_hub

  # The secret is made at each start (config/runtime.exs), so a cookie lives
  # as long as the hub. Only the window's LiveView uses the session.
  @session_options [store: :cookie, key: "_kiri_hub", signing_salt: "kiri-hub", same_site: "Strict"]

  # The window (#149). Only from the hub's own pages (127.0.0.1 or
  # localhost); a page of another site is refused by its Origin. Whether a
  # page may write is its key's (#161), never the peer's address: a page
  # through `ssh -L` comes from 127.0.0.1 too.
  socket "/live", Phoenix.LiveView.Socket,
    websocket: [
      # (`uri`: the host the page was opened at, for the desk's relay, #226.)
      connect_info: [:uri, session: @session_options],
      check_origin: ["//127.0.0.1", "//localhost"],
      # (Its line has the page's key, `t`, in the parameters: #241.)
      log: :debug
    ],
    longpoll: false

  plug :local_only

  # The page's scripts: Phoenix and LiveView as their packages ship them
  # (no build step, #147), the window's own, and the editor (#159), the
  # one built from assets/ (`mix assets.build`).
  plug Plug.Static, at: "/assets", from: {:phoenix, "priv/static"}, only: ~w(phoenix.min.js)
  plug Plug.Static, at: "/assets", from: {:phoenix_live_view, "priv/static"}, only: ~w(phoenix_live_view.min.js)

  plug Plug.Static,
    at: "/assets",
    from: :kiri_hub,
    only: ~w(window.js window.css editor.js chat.js chat.css desk.js favicon.svg)

  plug :mermaid

  if code_reloading? do
    plug Phoenix.CodeReloader
  end

  plug Plug.RequestId
  plug Plug.Telemetry, event_prefix: [:phoenix, :endpoint], log: {__MODULE__, :log_level, []}

  plug Plug.Parsers,
    parsers: [:json],
    pass: ["application/json"],
    json_decoder: Phoenix.json_library()

  plug Plug.Head
  plug Plug.Session, @session_options
  plug KiriHubWeb.Router

  # A request's line, but `/raw/<key>/…`'s: the path has a key in it (#241).
  @doc false
  def log_level(%{path_info: ["raw" | _]}), do: :debug
  def log_level(_), do: :info

  defp local_only(conn, opts), do: KiriHubWeb.Guard.local_only(conn, opts)
  defp mermaid(conn, opts), do: KiriHubWeb.Guard.mermaid(conn, opts)
end
