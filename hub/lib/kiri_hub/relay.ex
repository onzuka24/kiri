defmodule KiriHub.Relay do
  @moduledoc """
  The hub's relay to a web app on this machine (#226), for a web panel of
  the desk (#225) whose app keeps out of frames, or that a browser on
  another machine (`ssh -L`, #154) is to see: the hub listens on a port of
  its own on 127.0.0.1 and passes each request through to the app, its
  headers changed so that the app works there and the page may frame it:

    * `Host` is the app's, and an `Origin` or `Referer` of the relay's
      origin the app's (an app that checks the Origin of its WebSocket,
      as Phoenix does, takes it);
    * an answer loses its `X-Frame-Options` and its CSP's
      `frame-ancestors`, and a redirect to the app's origin goes to the
      relay's;
    * a WebSocket (hot reloading: Vite's, LiveView's) passes as it is,
      after the app's answer 101.

  A path is the app's as it is (no prefix of the relay's), so that the
  app's paths from the root (`/assets/…`) stay right.

  The relay wants a key of its own (never the hub's: an app's pages see
  what is sent to them). The panel's first address has it
  (`?kiri_relay=…`, `address/4`): the relay answers that with a cookie
  (`kiri_relay_<port>`, HttpOnly, SameSite=Strict: a page of another site
  cannot use it) and the address without the key. A request without the
  cookie is refused, and the hub's cookies (the relays' and the hub's
  session) are taken out of what the app gets.
  `Host` must be 127.0.0.1 or localhost, as the hub's (DNS rebinding).

  One request on a connection (`Connection: close` both ways): the bodies
  pass as they are, never read. The relay ends with its owner (the desk).
  """

  use GenServer, restart: :temporary

  @param "kiri_relay"
  @head_max 65_536
  @wait 30_000

  @doc "Starts a relay to `url` (`url:`), ended with `owner:`."
  def start(opts), do: DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {__MODULE__, opts})

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts)

  @doc "Where it listens and its key: `%{port: port, key: key}`."
  def info(pid), do: GenServer.call(pid, :info)

  @doc "The app it passes to from now on (a connection open keeps its own)."
  def retarget(pid, url), do: GenServer.call(pid, {:target, url})

  def stop(pid) do
    GenServer.stop(pid, :shutdown)
  catch
    :exit, _ -> :ok
  end

  @doc "The address of `url`'s page through the relay at `port` on `host` (the page's own), with the key."
  def address(host, port, key, url) do
    uri = URI.parse(url)
    query = URI.encode_query([{@param, key}])
    query = if uri.query in [nil, ""], do: query, else: uri.query <> "&" <> query
    "http://#{host}:#{port}#{uri.path || "/"}?#{query}"
  end

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    Process.monitor(Keyword.fetch!(opts, :owner))

    case :gen_tcp.listen(0, [:binary, ip: {127, 0, 0, 1}, active: false, reuseaddr: true, backlog: 128]) do
      {:ok, listen} ->
        {:ok, port} = :inet.port(listen)
        key = Base.url_encode64(:crypto.strong_rand_bytes(18), padding: false)
        me = self()
        acceptor = spawn_link(fn -> accept(listen, me) end)
        target = URI.parse(Keyword.fetch!(opts, :url))
        {:ok, %{listen: listen, port: port, key: key, target: target, acceptor: acceptor}}

      {:error, e} ->
        {:stop, e}
    end
  end

  @impl true
  def handle_call(:info, _, s), do: {:reply, %{port: s.port, key: s.key}, s}
  def handle_call(:conf, _, s), do: {:reply, %{target: s.target, key: s.key, port: s.port, relay: self()}, s}
  def handle_call({:target, url}, _, s), do: {:reply, :ok, %{s | target: URI.parse(url)}}

  @impl true
  def handle_info({:DOWN, _, :process, _, _}, s), do: {:stop, :shutdown, s}
  def handle_info({:EXIT, pid, reason}, %{acceptor: pid} = s), do: {:stop, reason, s}
  # (A connection that ended.)
  def handle_info({:EXIT, _, _}, s), do: {:noreply, s}
  def handle_info(_, s), do: {:noreply, s}

  @impl true
  def terminate(_, s) do
    :gen_tcp.close(s.listen)
    :ok
  end

  defp accept(listen, relay) do
    case :gen_tcp.accept(listen) do
      {:ok, client} ->
        conf = GenServer.call(relay, :conf)

        pid =
          spawn(fn ->
            receive do
              :go -> serve(client, conf)
            end
          end)

        :ok = :gen_tcp.controlling_process(client, pid)
        send(pid, :go)
        accept(listen, relay)

      {:error, :closed} ->
        :ok

      {:error, _} ->
        Process.sleep(100)
        accept(listen, relay)
    end
  end

  # A connection: linked to the relay, so that it ends with it.
  defp serve(client, conf) do
    Process.link(conf.relay)

    with {:ok, head, rest} <- read_head(client, ""),
         {:ok, line, headers} <- parse_head(head),
         [method, target, version] <- String.split(line, " ") do
      route(client, conf, {method, target, version}, headers, rest)
    end

    :gen_tcp.close(client)
  end

  defp route(client, conf, {_, target, _} = line, headers, rest) do
    host = header(headers, "host") || ""

    cond do
      not local?(host) ->
        reply(client, 403, "this relay answers to 127.0.0.1 and localhost only")

      (key = given_key(target)) != nil ->
        if Plug.Crypto.secure_compare(key, conf.key) do
          cookie = "#{cookie(conf)}=#{conf.key}; Path=/; HttpOnly; SameSite=Strict"
          reply(client, 303, "", [{"Location", without_key(target)}, {"Set-Cookie", cookie}])
        else
          reply(client, 403, "not this relay's key")
        end

      has_cookie?(headers, conf) ->
        pass(client, Map.put(conf, :origin, "http://" <> host), line, headers, rest)

      true ->
        reply(client, 403, "this relay wants the key of the hub's desk: open it from the desk's web panel")
    end
  end

  # To the app, and its answer back.
  defp pass(client, conf, {method, target, version}, headers, rest) do
    t = conf.target
    app = origin(t)
    upgrade = websocket?(headers)

    headers =
      Enum.flat_map(headers, fn {k, v} ->
        case String.downcase(k) do
          h when h in ~w(host connection keep-alive proxy-connection) -> []
          "upgrade" -> if upgrade, do: [{k, v}], else: []
          "cookie" -> if (v = drop_cookie(v, conf)) == "", do: [], else: [{k, v}]
          "origin" -> [{k, if(v == conf.origin, do: app, else: v)}]
          "referer" -> [{k, swap_origin(v, conf.origin, app)}]
          _ -> [{k, v}]
        end
      end)

    headers = [{"Host", authority(t)} | headers] ++ [{"Connection", if(upgrade, do: "Upgrade", else: "close")}]

    case connect(t) do
      {:ok, up} ->
        up_send(up, ["#{method} #{target} #{version}\r\n", lines(headers), "\r\n", rest])
        :inet.setopts(client, active: :once)
        up_active(up)
        loop(client, up, conf, {:head, ""})
        up_close(up)

      {:error, e} ->
        reply(client, 502, "nothing answers at #{app} (#{inspect(e)})")
    end
  end

  defp loop(client, {_, sock} = up, conf, state) do
    receive do
      {:tcp, ^client, data} ->
        up_send(up, data)
        :inet.setopts(client, active: :once)
        loop(client, up, conf, state)

      {:tcp_closed, ^client} ->
        :ok

      {:tcp_error, ^client, _} ->
        :ok

      {tag, ^sock, data} when tag in [:tcp, :ssl] ->
        state = answer(client, conf, state, data)
        up_active(up)
        loop(client, up, conf, state)

      {tag, ^sock} when tag in [:tcp_closed, :ssl_closed] ->
        case state do
          {:head, ""} -> reply(client, 502, "the app closed without an answer")
          {:head, buf} -> :gen_tcp.send(client, buf)
          :pass -> :ok
        end

      {tag, ^sock, _} when tag in [:tcp_error, :ssl_error] ->
        :ok
    end
  end

  defp answer(client, _, :pass, data) do
    :gen_tcp.send(client, data)
    :pass
  end

  defp answer(client, conf, {:head, buf}, data) do
    buf = buf <> data

    case :binary.match(buf, "\r\n\r\n") do
      {at, 4} ->
        head = binary_part(buf, 0, at)
        rest = binary_part(buf, at + 4, byte_size(buf) - at - 4)

        {:ok, line, headers} = parse_head(head)
        status = status(line)

        if status in 100..199 and status != 101 do
          # (An interim answer, 100 Continue: the answer comes after it.)
          :gen_tcp.send(client, [head, "\r\n\r\n"])
          answer(client, conf, {:head, ""}, rest)
        else
          :gen_tcp.send(client, [line, "\r\n", lines(answer_headers(headers, status, conf)), "\r\n", rest])
          :pass
        end

      :nomatch when byte_size(buf) > @head_max ->
        answer(client, conf, :pass, buf)

      :nomatch ->
        {:head, buf}
    end
  end

  defp answer_headers(headers, status, conf) do
    headers =
      Enum.flat_map(headers, fn {k, v} ->
        case String.downcase(k) do
          "x-frame-options" -> []
          "content-security-policy" -> if (v = drop_ancestors(v)) == "", do: [], else: [{k, v}]
          "location" -> [{k, relocate(v, conf)}]
          h when h in ["connection", "keep-alive"] and status != 101 -> []
          _ -> [{k, v}]
        end
      end)

    if status == 101, do: headers, else: headers ++ [{"Connection", "close"}]
  end

  @doc false
  def drop_ancestors(csp) do
    csp
    |> String.split(";")
    |> Enum.reject(&(&1 |> String.trim() |> String.downcase() |> String.starts_with?("frame-ancestors")))
    |> Enum.join(";")
    |> String.trim()
    |> then(&if(String.replace(&1, ~r/[\s;]/, "") == "", do: "", else: &1))
  end

  # A redirect to the app's own origin: to the relay's.
  defp relocate(v, conf) do
    case URI.new(v) do
      {:ok, %URI{scheme: s, host: h, port: p} = u}
      when s in ["http", "https"] and h in ["localhost", "127.0.0.1"] and p == conf.target.port ->
        conf.origin <> URI.to_string(%{u | scheme: nil, host: nil, port: nil, userinfo: nil, authority: nil})

      _ ->
        v
    end
  end

  defp swap_origin(v, from, to) do
    if v == from or String.starts_with?(v, from <> "/"), do: to <> String.replace_prefix(v, from, ""), else: v
  end

  defp origin(t), do: "#{t.scheme}://#{authority(t)}"
  defp authority(t), do: "#{t.host}:#{t.port}"

  defp local?(host) do
    String.downcase(String.replace(host, ~r/:\d+$/, "")) in ["127.0.0.1", "localhost"]
  end

  defp websocket?(headers) do
    conn = (header(headers, "connection") || "") |> String.downcase() |> String.split(",") |> Enum.map(&String.trim/1)
    "upgrade" in conn and String.downcase(header(headers, "upgrade") || "") == "websocket"
  end

  defp cookie(conf), do: "kiri_relay_#{conf.port}"

  defp has_cookie?(headers, conf) do
    want = cookie(conf) <> "="

    Enum.any?(headers, fn {k, v} ->
      String.downcase(k) == "cookie" and
        Enum.any?(String.split(v, ";"), fn c ->
          c = String.trim(c)
          String.starts_with?(c, want) and Plug.Crypto.secure_compare(String.replace_prefix(c, want, ""), conf.key)
        end)
    end)
  end

  # The hub's cookies are not the app's: the relays' keys, and the hub's
  # session (a cookie is the host's, whatever the port: the browser sends
  # the hub's to every port of 127.0.0.1).
  defp drop_cookie(v, _conf) do
    v
    |> String.split(";")
    |> Enum.map(&String.trim/1)
    |> Enum.reject(&(&1 == "" or String.starts_with?(&1, ["kiri_relay_", "_kiri_hub="])))
    |> Enum.join("; ")
  end

  defp given_key(target) do
    with [_, query] <- String.split(target, "?", parts: 2) do
      try do
        URI.decode_query(query)[@param]
      rescue
        _ -> nil
      end
    else
      _ -> nil
    end
  end

  defp without_key(target) do
    [path, query] = String.split(target, "?", parts: 2)

    case Enum.reject(String.split(query, "&"), &(&1 == @param or String.starts_with?(&1, @param <> "="))) do
      [] -> path
      rest -> path <> "?" <> Enum.join(rest, "&")
    end
  end

  defp header(headers, name) do
    Enum.find_value(headers, fn {k, v} -> if String.downcase(k) == name, do: v end)
  end

  defp status(line) do
    case String.split(line, " ", parts: 3) do
      [_, code | _] ->
        case Integer.parse(code) do
          {n, ""} -> n
          _ -> 0
        end

      _ ->
        0
    end
  end

  defp read_head(sock, buf) do
    case :binary.match(buf, "\r\n\r\n") do
      {at, 4} ->
        {:ok, binary_part(buf, 0, at), binary_part(buf, at + 4, byte_size(buf) - at - 4)}

      :nomatch when byte_size(buf) > @head_max ->
        {:error, :too_big}

      :nomatch ->
        case :gen_tcp.recv(sock, 0, @wait) do
          {:ok, data} -> read_head(sock, buf <> data)
          error -> error
        end
    end
  end

  defp parse_head(head) do
    [line | rest] = String.split(head, "\r\n")
    {:ok, line, for(h <- rest, [k, v] <- [String.split(h, ":", parts: 2)], do: {k, String.trim(v)})}
  end

  defp lines(headers), do: for({k, v} <- headers, do: [k, ": ", to_string(v), "\r\n"])

  defp reply(client, status, text, extra \\ []) do
    reason = %{303 => "See Other", 403 => "Forbidden", 502 => "Bad Gateway"}[status]
    body = if text == "", do: "", else: text <> "\n"

    headers =
      [{"Content-Type", "text/plain; charset=utf-8"}, {"Content-Length", byte_size(body)}] ++
        extra ++ [{"Cache-Control", "no-store"}, {"Referrer-Policy", "no-referrer"}, {"Connection", "close"}]

    :gen_tcp.send(client, ["HTTP/1.1 #{status} #{reason}\r\n", lines(headers), "\r\n", body])
  end

  # The app: "localhost" may be IPv6 only (Node's servers), so both.
  defp connect(%URI{scheme: scheme, host: host, port: port}) do
    addrs = if host == "localhost", do: [{127, 0, 0, 1}, {0, 0, 0, 0, 0, 0, 0, 1}], else: [String.to_charlist(host)]

    Enum.reduce_while(addrs, {:error, :econnrefused}, fn addr, _ ->
      case connect(scheme, addr, host, port) do
        {:ok, _} = ok -> {:halt, ok}
        error -> {:cont, error}
      end
    end)
  end

  defp connect("https", addr, host, port) do
    {:ok, _} = Application.ensure_all_started(:ssl)
    # (Only on this machine: a development server's certificate is its own.)
    sni = if host =~ ~r/^[\d.]+$/, do: :disable, else: String.to_charlist(host)
    opts = [:binary, active: false, verify: :verify_none, server_name_indication: sni]

    with {:ok, s} <- :ssl.connect(addr, port, opts, 5_000), do: {:ok, {:ssl, s}}
  end

  defp connect(_, addr, _, port) do
    with {:ok, s} <- :gen_tcp.connect(addr, port, [:binary, active: false], 5_000), do: {:ok, {:tcp, s}}
  end

  defp up_send({:tcp, s}, data), do: :gen_tcp.send(s, data)
  defp up_send({:ssl, s}, data), do: :ssl.send(s, data)
  defp up_active({:tcp, s}), do: :inet.setopts(s, active: :once)
  defp up_active({:ssl, s}), do: :ssl.setopts(s, active: :once)
  defp up_close({:tcp, s}), do: :gen_tcp.close(s)
  defp up_close({:ssl, s}), do: :ssl.close(s)
end
