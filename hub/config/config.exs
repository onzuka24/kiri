import Config

# The hub listens on 127.0.0.1 only (#7): whoever reaches kiri's socket
# through it could run anything with `:!`. Showing it to other machines is
# #154, and it will need its own setting and authentication.
config :kiri_hub, KiriHubWeb.Endpoint,
  url: [host: "localhost"],
  http: [ip: {127, 0, 0, 1}],
  adapter: Bandit.PhoenixAdapter,
  render_errors: [formats: [json: KiriHubWeb.ErrorJSON], layout: false],
  pubsub_server: KiriHub.PubSub,
  live_view: [signing_salt: "kiri-hub-window"]

config :logger, :default_formatter, format: "$time $metadata[$level] $message\n"

config :phoenix, :json_library, Jason

# Follow the kiri session of the hub's directory and open the tools' socket
# (#148). config/runtime.exs reads where from the environment.
config :kiri_hub, :kiri, watch: true

if config_env() == :dev do
  config :kiri_hub, KiriHubWeb.Endpoint, code_reloader: true, debug_errors: true

  # kiri-hub starts the hub as this (`mix phx.server`), for days: not every
  # LiveView event and its parameters, the pages' keys among them (#241).
  config :logger, level: :info

  # The editor (#159) is built again as assets/ changes, once `mix setup`
  # has fetched what it is built from.
  assets = Path.expand("../assets", __DIR__)

  if File.dir?(Path.join(assets, "node_modules")) do
    config :kiri_hub, KiriHubWeb.Endpoint, watchers: [npm: ["run", "watch", cd: assets]]
  end

  config :phoenix, :plug_init_mode, :runtime
end

if config_env() == :test do
  config :kiri_hub, KiriHubWeb.Endpoint, server: false
  config :kiri_hub, :kiri, watch: false
  # No panel of the rest's on the person's screen from the tests (#266).
  config :kiri_hub, :notify_panel, false
  config :logger, level: :warning
  config :phoenix, :plug_init_mode, :runtime
end
