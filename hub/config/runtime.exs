import Config

# A new secret at every start: the hub keeps no sessions across restarts, and
# nothing secret is written in the repository.
config :kiri_hub, KiriHubWeb.Endpoint,
  http: [port: String.to_integer(System.get_env("KIRI_HUB_PORT", "4000"))],
  secret_key_base: Base.encode64(:crypto.strong_rand_bytes(48))

# The window (#149): the token its URL must carry, new at each start (the hub
# prints the URL), and a local mermaid.min.js to use instead of the CDN.
config :kiri_hub,
  token: Base.url_encode64(:crypto.strong_rand_bytes(24), padding: false),
  mermaid: System.get_env("KIRI_HUB_MERMAID")

# Which kiri to follow: KIRI_SOCKET (a kiri gives it to what it starts, #108)
# when a kiri answers there, else the session working in KIRI_HUB_DIR (the
# hub's working directory if not given) or in a directory above it. The
# tools' socket: KIRI_HUB_SOCKET, else $TMPDIR/kiri/hub.sock. KIRI_HUB_ONCE=1
# (kiri-hub, #182): the hub ends when the kiri it follows ends. Any other
# hub follows every kiri session too (#153), and the pages show the one above
# unless they name another (`?s=`).
once = System.get_env("KIRI_HUB_ONCE") == "1"

config :kiri_hub, :kiri,
  cwd: System.get_env("KIRI_HUB_DIR"),
  socket: System.get_env("KIRI_SOCKET"),
  tool_socket: System.get_env("KIRI_HUB_SOCKET"),
  once: once,
  all: not once
