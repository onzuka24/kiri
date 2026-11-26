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
end
