defmodule KiriHub.MixProject do
  use Mix.Project

  def project do
    [
      app: :kiri_hub,
      version: "0.3.0",
      elixir: "~> 1.17",
      elixirc_paths: elixirc_paths(Mix.env()),
      start_permanent: Mix.env() == :prod,
      deps: deps(),
      aliases: aliases(),
      listeners: [Phoenix.CodeReloader]
    ]
  end

  def application do
    [
      mod: {KiriHub.Application, []},
      # :inets for :httpc (a web panel's app asked whether it may be framed, #225).
      extra_applications: [:logger, :runtime_tools, :inets]
    ]
  end

  defp elixirc_paths(:test), do: ["lib", "test/support"]
  defp elixirc_paths(_), do: ["lib"]

  # Few dependencies (#147): each one has its license checked (CLAUDE.md,
  # the steps to verify, 6). LiveView is the window (#149); its tests read
  # the pages with lazy_html. MDEx (comrak) makes the documents' page out of
  # Markdown (#172), with no raw HTML and no unsafe links.
  defp deps do
    [
      {:phoenix, "~> 1.8.17"},
      {:phoenix_live_view, "~> 1.2"},
      {:jason, "~> 1.2"},
      {:bandit, "~> 1.5"},
      {:mdex, "~> 0.14.6"},
      {:lazy_html, ">= 0.1.0", only: :test}
    ]
  end

  # The editor in the browser (#159) is CodeMirror 6, from npm
  # (assets/package.json, every package MIT), bundled by esbuild into
  # priv/static/editor.js. The rest of the pages has no build step.
  defp aliases do
    [
      setup: ["deps.get", "assets.setup", "assets.build"],
      "assets.setup": ["cmd --cd assets npm ci"],
      "assets.build": ["cmd --cd assets npm run build"],
      # The rest's panel (#266): macOS only, by hand; not built, a notification.
      # (`mix cmd` runs no shell: `sh -c` for the `&&`.)
      "notify.build": ["cmd sh -c 'mkdir -p priv/native && swiftc -O native/notify.swift -o priv/native/kiri-notify'"]
    ]
  end
end
