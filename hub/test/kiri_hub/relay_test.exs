defmodule KiriHub.RelayTest do
  # The hub's relay to a web app on this machine (#226): its key, the
  # headers it changes both ways, a WebSocket through it. The app is a tiny
  # server that tells the test what it was asked and answers as told; the
  # browser is a few lines over :gen_tcp.
  use ExUnit.Case, async: true

  alias KiriHub.Relay

  setup do
    {:ok, app} = :gen_tcp.listen(0, [:binary, active: false, ip: {127, 0, 0, 1}, reuseaddr: true])
    {:ok, port} = :inet.port(app)
    {:ok, relay} = Relay.start(url: "http://localhost:#{port}/start", owner: self())
    on_exit(fn -> Relay.stop(relay) end)
    %{port: rport, key: key} = Relay.info(relay)
    {:ok, app: app, port: port, relay: relay, rport: rport, key: key, cookie: "kiri_relay_#{rport}=#{key}"}
  end

  test "the key: in the first address, then a cookie; none, or another, is refused", c do
    assert Relay.address("localhost", c.rport, c.key, "http://localhost:#{c.port}/a?b=1") ==
             "http://localhost:#{c.rport}/a?b=1&kiri_relay=#{c.key}"

    assert Relay.address("127.0.0.1", 9, "k", "http://localhost:3000") == "http://127.0.0.1:9/?kiri_relay=k"

    {head, _} = ask(c, "GET /a?b=1&kiri_relay=#{c.key} HTTP/1.1\r\nHost: localhost:#{c.rport}\r\n\r\n")
    assert head =~ ~r{^HTTP/1.1 303}
    assert head =~ "\r\nLocation: /a?b=1\r\n"
    assert head =~ "\r\nSet-Cookie: #{c.cookie}; Path=/; HttpOnly; SameSite=Strict\r\n"

    {head, body} = ask(c, "GET / HTTP/1.1\r\nHost: localhost:#{c.rport}\r\n\r\n")
    assert head =~ ~r{^HTTP/1.1 403}
    assert body =~ "wants the key"

    {head, _} = ask(c, "GET /?kiri_relay=nope HTTP/1.1\r\nHost: localhost:#{c.rport}\r\n\r\n")
    assert head =~ ~r{^HTTP/1.1 403}
    {head, _} = ask(c, "GET / HTTP/1.1\r\nHost: localhost:#{c.rport}\r\nCookie: kiri_relay_#{c.rport}=nope\r\n\r\n")
    assert head =~ ~r{^HTTP/1.1 403}

    # Another host's name for 127.0.0.1 (DNS rebinding): refused, key or not.
    {head, _} = ask(c, "GET / HTTP/1.1\r\nHost: evil.example:#{c.rport}\r\nCookie: #{c.cookie}\r\n\r\n")
    assert head =~ ~r{^HTTP/1.1 403}
  end

  test "to the app as its own, and its answer framed and redirected here", c do
    csp = "default-src 'self'; frame-ancestors 'self'; img-src *"

    answer =
      "HTTP/1.1 302 Found\r\nX-Frame-Options: SAMEORIGIN\r\nContent-Security-Policy: #{csp}\r\n" <>
        "Location: http://localhost:#{c.port}/next?x=1\r\nKeep-Alive: timeout=5\r\nContent-Length: 2\r\n\r\nok"

    serve(c.app, answer)
    relay = "http://localhost:#{c.rport}"

    {head, body} =
      ask(
        c,
        "POST /form HTTP/1.1\r\nHost: localhost:#{c.rport}\r\nOrigin: #{relay}\r\nReferer: #{relay}/page\r\n" <>
          "Cookie: a=1; #{c.cookie}; _kiri_hub=s; kiri_relay_1=k; b=2\r\nConnection: keep-alive\r\n" <>
          "Content-Length: 5\r\n\r\nhello"
      )

    assert_receive {:asked, asked}
    assert asked =~ ~r{^POST /form HTTP/1.1\r\n}
    assert asked =~ "\r\nHost: localhost:#{c.port}\r\n"
    assert asked =~ "\r\nOrigin: http://localhost:#{c.port}\r\n"
    assert asked =~ "\r\nReferer: http://localhost:#{c.port}/page\r\n"
    assert asked =~ "\r\nCookie: a=1; b=2\r\n"
    assert asked =~ "\r\nConnection: close\r\n"
    refute asked =~ "keep-alive"
    refute asked =~ "kiri_relay"
    assert String.ends_with?(asked, "\r\n\r\nhello")

    assert head =~ ~r{^HTTP/1.1 302 Found}
    refute head =~ ~r/x-frame-options/i
    assert head =~ "\r\nContent-Security-Policy: default-src 'self'; img-src *\r\n"
    assert head =~ "\r\nLocation: #{relay}/next?x=1\r\n"
    assert head =~ "\r\nConnection: close\r\n"
    refute head =~ "Keep-Alive"
    assert body == "ok"
  end

  test "a WebSocket passes both ways after the 101; the app's address can change", c do
    serve(c.app, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n", :echo)
    {:ok, s} = :gen_tcp.connect({127, 0, 0, 1}, c.rport, [:binary, active: false])

    :gen_tcp.send(
      s,
      "GET /live HTTP/1.1\r\nHost: 127.0.0.1:#{c.rport}\r\nCookie: #{c.cookie}\r\n" <>
        "Connection: keep-alive, Upgrade\r\nUpgrade: websocket\r\nOrigin: http://127.0.0.1:#{c.rport}\r\n\r\n"
    )

    assert_receive {:asked, asked}
    assert asked =~ "\r\nUpgrade: websocket\r\n"
    assert asked =~ "\r\nConnection: Upgrade\r\n"
    assert asked =~ "\r\nOrigin: http://localhost:#{c.port}\r\n"
    {:ok, head} = :gen_tcp.recv(s, 0, 2_000)
    assert head =~ ~r{^HTTP/1.1 101 .*\r\nConnection: Upgrade\r\n\r\n$}s
    :gen_tcp.send(s, "ping")
    assert {:ok, "ping"} = :gen_tcp.recv(s, 0, 2_000)
    :gen_tcp.close(s)

    # Nothing at the new address: the browser is told so.
    {:ok, l} = :gen_tcp.listen(0, ip: {127, 0, 0, 1})
    {:ok, gone} = :inet.port(l)
    :gen_tcp.close(l)
    :ok = Relay.retarget(c.relay, "http://127.0.0.1:#{gone}/")
    {head, body} = ask(c, "GET / HTTP/1.1\r\nHost: localhost:#{c.rport}\r\nCookie: #{c.cookie}\r\n\r\n")
    assert head =~ ~r{^HTTP/1.1 502}
    assert body =~ "nothing answers at http://127.0.0.1:#{gone}"
  end

  test "it ends with its owner" do
    owner = spawn(fn -> Process.sleep(:infinity) end)
    {:ok, relay} = Relay.start(url: "http://localhost:1/", owner: owner)
    ref = Process.monitor(relay)
    Process.exit(owner, :kill)
    assert_receive {:DOWN, ^ref, :process, _, _}, 2_000
  end

  test "a CSP without frame-ancestors, and one with nothing else" do
    assert Relay.drop_ancestors("frame-ancestors 'none'") == ""
    assert Relay.drop_ancestors("frame-ancestors 'none';") == ""
    assert Relay.drop_ancestors("script-src 'self'; FRAME-ANCESTORS 'self'") == "script-src 'self'"
  end

  # One request through the relay, read till it closes: {head, body}.
  defp ask(c, request) do
    {:ok, s} = :gen_tcp.connect({127, 0, 0, 1}, c.rport, [:binary, active: false])
    :gen_tcp.send(s, request)
    all = read_all(s, "")
    [head, body] = String.split(all, "\r\n\r\n", parts: 2)
    {head <> "\r\n", body}
  end

  defp read_all(s, acc) do
    case :gen_tcp.recv(s, 0, 3_000) do
      {:ok, data} -> read_all(s, acc <> data)
      {:error, _} -> acc
    end
  end

  # The app: one connection, what it was asked to the test (the head and
  # the body that came with it), then `answer`; `:echo` then echoes.
  defp serve(l, answer, then \\ :close) do
    test = self()

    spawn_link(fn ->
      {:ok, c} = :gen_tcp.accept(l)
      asked = read_asked(c, "")
      send(test, {:asked, asked})
      :gen_tcp.send(c, answer)

      if then == :echo do
        {:ok, data} = :gen_tcp.recv(c, 0, 2_000)
        :gen_tcp.send(c, data)
        Process.sleep(200)
      end

      :gen_tcp.close(c)
    end)
  end

  # The head, and as much body as its Content-Length says.
  defp read_asked(c, acc) do
    case String.split(acc, "\r\n\r\n", parts: 2) do
      [head, body] ->
        want =
          case Regex.run(~r/\r\nContent-Length: (\d+)/i, head) do
            [_, n] -> String.to_integer(n)
            nil -> 0
          end

        if byte_size(body) >= want, do: acc, else: more(c, acc)

      _ ->
        more(c, acc)
    end
  end

  defp more(c, acc) do
    {:ok, data} = :gen_tcp.recv(c, 0, 2_000)
    read_asked(c, acc <> data)
  end
end
