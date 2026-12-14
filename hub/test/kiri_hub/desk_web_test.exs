defmodule KiriHub.DeskWebTest do
  # A web panel's address and its app's answer (#225): which addresses the
  # desk frames, and whether an app on this machine lets a page of another
  # origin frame it. The apps are tiny servers answering every request.
  use ExUnit.Case, async: true

  alias KiriHub.Desk

  test "an address: http or https on localhost or 127.0.0.1" do
    assert Desk.web_url("http://localhost:3000/a?b=1") == {:ok, "http://localhost:3000/a?b=1"}
    assert Desk.web_url(" https://127.0.0.1:8443 ") == {:ok, "https://127.0.0.1:8443"}
    assert Desk.web_url("localhost:5173") == {:ok, "http://localhost:5173"}

    for bad <- ["http://example.com:3000", "file:///etc/passwd", "javascript:alert(1)", "http://u@localhost:3000"],
        do: assert({:error, "a web panel shows" <> _} = Desk.web_url(bad))

    assert {:error, "an address has no spaces"} = Desk.web_url("http://localhost:3000/a b")
    assert {:error, "no address"} = Desk.web_url(nil)
  end

  test "the hub's own pages are not framed" do
    port = KiriHub.port()
    if port > 0, do: assert({:error, "that is the hub itself"} = Desk.web_url("http://127.0.0.1:#{port}/"))
  end

  test "an app that lets itself be framed, and one that keeps out" do
    assert Desk.framing(app([])) == :ok
    assert Desk.framing(app([{"X-Frame-Options", "SAMEORIGIN"}])) == {:refused, "it says X-Frame-Options: SAMEORIGIN"}
    assert {:refused, "it says X-Frame-Options: DENY"} = Desk.framing(app([{"x-frame-options", "deny"}]))

    csp = {"Content-Security-Policy", "default-src 'self'; frame-ancestors 'self'"}
    assert Desk.framing(app([csp])) == {:refused, "its Content-Security-Policy says frame-ancestors 'self'"}

    # frame-ancestors comes first; any source naming this machine may let it in.
    both = [{"Content-Security-Policy", "frame-ancestors http://127.0.0.1:*"}, {"X-Frame-Options", "DENY"}]
    assert Desk.framing(app(both)) == :ok
    assert Desk.framing(app([{"Content-Security-Policy", "frame-ancestors *"}])) == :ok
  end

  test "nothing answering there" do
    {:ok, l} = :gen_tcp.listen(0, ip: {127, 0, 0, 1})
    {:ok, port} = :inet.port(l)
    :gen_tcp.close(l)
    assert Desk.framing("http://127.0.0.1:#{port}/") == {:down, "nothing answers there (yet?)"}
  end

  # An app on this machine: every request answered with `headers`.
  defp app(headers) do
    {:ok, l} = :gen_tcp.listen(0, [:binary, active: false, ip: {127, 0, 0, 1}])
    {:ok, port} = :inet.port(l)
    spawn_link(fn -> serve(l, headers) end)
    "http://127.0.0.1:#{port}/"
  end

  defp serve(l, headers) do
    with {:ok, c} <- :gen_tcp.accept(l) do
      _ = :gen_tcp.recv(c, 0, 2_000)
      more = Enum.map_join(headers, fn {k, v} -> "#{k}: #{v}\r\n" end)
      head = "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 2\r\nconnection: close\r\n"
      :gen_tcp.send(c, head <> more <> "\r\nhi")
      :gen_tcp.close(c)
      serve(l, headers)
    end
  end
end
