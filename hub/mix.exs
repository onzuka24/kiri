defmodule KiriHub.MixProject do
  use Mix.Project

  def project do
    [
      app: :kiri_hub,
      version: "0.1.0",
      elixir: "~> 1.17",
      elixirc_paths: elixirc_paths(Mix.env()),
      start_permanent: Mix.env() == :prod,
      deps: deps(),
      listeners: [Phoenix.CodeReloader]
    ]
  end

  def application do
    [
      mod: {KiriHub.Application, []},
      extra_applications: [:logger, :runtime_tools]
    ]
  end

  defp elixirc_paths(:test), do: ["lib", "test/support"]
  defp elixirc_paths(_), do: ["lib"]

  # Few dependencies (#147): each one has its license checked (CLAUDE.md,
  # the steps to verify, 6). LiveView is the window (#149); its tests read
  # the pages with lazy_html.
  defp deps do
    [
      {:phoenix, "~> 1.8.17"},
      {:phoenix_live_view, "~> 1.2"},
      {:jason, "~> 1.2"},
      {:bandit, "~> 1.5"},
      {:lazy_html, ">= 0.1.0", only: :test}
    ]
  end
end
