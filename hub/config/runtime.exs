import Config

# A new secret at every start: the hub keeps no sessions across restarts, and
# nothing secret is written in the repository.
config :kiri_hub, KiriHubWeb.Endpoint,
  http: [port: String.to_integer(System.get_env("KIRI_HUB_PORT", "4000"))],
  secret_key_base: Base.encode64(:crypto.strong_rand_bytes(48))
