defmodule KiriHubWeb.GuardTest do
  use KiriHubWeb.ConnCase, async: false

  import Phoenix.LiveViewTest

  defp local(conn), do: %{conn | host: "127.0.0.1"}

  test "answers only 127.0.0.1 and localhost", %{conn: conn} do
    assert conn |> get("/?t=#{KiriHub.token()}") |> response(403) =~ "only 127.0.0.1"
    assert conn |> local() |> get("/assets/phoenix.min.js") |> response(200)
    assert %{conn | host: "localhost"} |> get("/?t=#{KiriHub.token()}") |> response(200)
  end

  test "the page's icon is kiri's mark, served as an asset", %{conn: conn} do
    html = conn |> local() |> get("/?t=#{KiriHub.token()}") |> html_response(200)
    assert html =~ ~s(<link rel="icon" type="image/svg+xml" href="/assets/favicon.svg")
    icon = conn |> local() |> get("/assets/favicon.svg")
    assert response(icon, 200) =~ "<svg"
    assert hd(get_resp_header(icon, "content-type")) =~ "image/svg+xml"
  end

  test "the page needs the token", %{conn: conn} do
    assert conn |> local() |> get("/") |> response(403) =~ "token"
    assert conn |> local() |> get("/?t=wrong") |> response(403) =~ "token"
  end

  test "runs only its own scripts, and tells no other site the URL", %{conn: conn} do
    conn = conn |> local() |> get("/?t=#{KiriHub.token()}")
    html = html_response(conn, 200)
    [csp] = get_resp_header(conn, "content-security-policy")
    [_, nonce] = Regex.run(~r/script-src 'nonce-([^']+)'/, csp)
    assert csp =~ "default-src 'none'"
    assert csp =~ KiriHub.mermaid_cdn()
    assert csp =~ "frame-ancestors 'none'"
    scripts = Regex.scan(~r/<script([^>]*)>/, html)
    assert length(scripts) == 3
    for [_, attrs] <- scripts, do: assert(attrs =~ ~s(nonce="#{nonce}"))
    assert get_resp_header(conn, "referrer-policy") == ["no-referrer"]
    assert get_resp_header(conn, "cache-control") == ["no-store"]
  end

  test "the LiveView checks the token again, and says when no kiri is followed", %{conn: conn} do
    conn = local(conn)
    {:ok, _view, html} = conn |> put_connect_params(%{"t" => "wrong"}) |> live("/?t=#{KiriHub.token()}")
    assert html =~ "the URL needs the token"
    {:ok, _view, html} = conn |> put_connect_params(%{"t" => KiriHub.token()}) |> live("/?t=#{KiriHub.token()}")
    assert html =~ "no kiri session"
  end
end
