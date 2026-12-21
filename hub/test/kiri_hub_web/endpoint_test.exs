defmodule KiriHubWeb.EndpointTest do
  use ExUnit.Case, async: true

  # Showing the hub to other machines is a decision of its own (#154).
  test "listens on 127.0.0.1 only" do
    http = Application.fetch_env!(:kiri_hub, KiriHubWeb.Endpoint)[:http]
    assert http[:ip] == {127, 0, 0, 1}
  end

  test "has a secret of its own at every start" do
    assert byte_size(KiriHubWeb.Endpoint.config(:secret_key_base)) >= 64
  end

  # kiri-hub's hub runs as dev for days: no line per event, and none with
  # what a terminal is typed or a page's key (#241).
  test "logs no keys, and nothing typed into a terminal" do
    dev = Config.Reader.read!("config/config.exs", env: :dev)
    assert dev[:logger][:level] == :info
    assert KiriHubWeb.TermLive.__live__()[:log] == false

    [{"/live", Phoenix.LiveView.Socket, opts}] = KiriHubWeb.Endpoint.__sockets__()
    assert opts[:websocket][:log] == :debug

    assert KiriHubWeb.Endpoint.log_level(%Plug.Conn{path_info: ["raw", "key", "a.html"]}) == :debug
    assert KiriHubWeb.Endpoint.log_level(%Plug.Conn{path_info: ["desk"]}) == :info
  end
end
