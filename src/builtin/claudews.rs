//! The transport of Claude Code's IDE integration (#17): a WebSocket server
//! (RFC 6455) on 127.0.0.1 and the lock file through which Claude Code finds
//! it (`~/.claude/ide/<port>.lock`). Written with std only, SHA-1 and base64
//! included, so that the feature adds no crate (#10). It knows nothing of
//! MCP: whole text messages go to the editor as JSON values (`claude.rs`).
//!
//! Threads: one accepts connections, one reads each connection. Events go to
//! the editor over a channel, each followed by a call of the waker when there
//! is a screen; without one the editor polls the channel. Writes (the
//! editor's messages, the reader's pongs and closes) take one lock per
//! connection, so frames never interleave.

use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::editor::Waker;

/// What a connection did, in the order it happened.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The handshake passed (the token was right).
    Connected(u64),
    /// A whole text message that was valid JSON.
    Message(u64, Value),
    /// The connection is gone, closed by either side or broken.
    Closed(u64),
}

/// The most the request line and headers of the handshake may take.
const MAX_HEAD: usize = 16 * 1024;
/// The most one message may take, all its fragments together.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;
/// A client that connects and says nothing is dropped after this.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// A client that stops reading fails the write after this (the editor's
/// thread is the one that sends).
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_HEADER: &str = "x-claude-code-ide-authorization";
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

const BAD_REQUEST: &str = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
const UNAUTHORIZED: &str = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// The writing half of a connection.
struct Conn(Mutex<TcpStream>);

impl Conn {
    /// Writes whole frames; a failed write breaks the connection (part of a
    /// frame may have gone out), which ends its reader.
    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut s = lock(&self.0);
        let r = s.write_all(bytes);
        if r.is_err() {
            let _ = s.shutdown(Shutdown::Both);
        }
        r
    }

    fn shutdown(&self) {
        let _ = lock(&self.0).shutdown(Shutdown::Both);
    }
}

struct Shared {
    conns: Mutex<HashMap<u64, Arc<Conn>>>,
    /// Set under the `conns` lock, so a handshake that ends while stopping
    /// does not add a connection after `stop` closed them all.
    stop: AtomicBool,
}

pub struct Server {
    port: u16,
    token: String,
    lock: PathBuf,
    /// What was written to the lock file, to remove it only if still ours.
    lock_text: String,
    shared: Arc<Shared>,
    /// The accept thread; `None` once stopped.
    accept: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on 127.0.0.1 (any free port) and writes the lock file in
    /// `lock_dir` (None: `default_lock_dir`).
    pub fn start(
        lock_dir: Option<PathBuf>,
        workspace: Vec<PathBuf>,
        waker: Option<Waker>,
    ) -> io::Result<(Server, Receiver<Event>)> {
        let dir = lock_dir
            .or_else(default_lock_dir)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory for the lock file"))?;
        let token = uuid4()?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let folders: Vec<String> = workspace
            .iter()
            .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()).to_string_lossy().into_owned())
            .collect();
        let lock_text = serde_json::json!({
            "pid": std::process::id(),
            "workspaceFolders": folders,
            "ideName": "kiri",
            "transport": "ws",
            "runningInWindows": false,
            "authToken": token,
        })
        .to_string();
        let lock = write_lock(&dir, port, &lock_text)?;
        let shared = Arc::new(Shared { conns: Mutex::new(HashMap::new()), stop: AtomicBool::new(false) });
        let (tx, rx) = mpsc::channel();
        let spawned = {
            let shared = shared.clone();
            let token: Arc<str> = token.as_str().into();
            thread::Builder::new()
                .name("claude-ws".into())
                .spawn(move || accept_loop(listener, shared, token, tx, waker))
        };
        let accept = match spawned {
            Ok(h) => h,
            Err(e) => {
                let _ = fs::remove_file(&lock);
                return Err(e);
            }
        };
        Ok((Server { port, token, lock, lock_text, shared, accept: Some(accept) }, rx))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock
    }

    /// Sends one JSON message to a connection as a text frame. Err if it is
    /// gone.
    pub fn send(&self, conn: u64, msg: &Value) -> io::Result<()> {
        let c = lock(&self.shared.conns)
            .get(&conn)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "no such connection"))?;
        c.write(&encode(TEXT, msg.to_string().as_bytes()))
    }

    /// Sends to every open connection (notifications such as
    /// selection_changed).
    pub fn broadcast(&self, msg: &Value) {
        let conns: Vec<Arc<Conn>> = lock(&self.shared.conns).values().cloned().collect();
        if conns.is_empty() {
            return;
        }
        let frame = encode(TEXT, msg.to_string().as_bytes());
        for c in conns {
            let _ = c.write(&frame);
        }
    }

    pub fn connections(&self) -> usize {
        lock(&self.shared.conns).len()
    }

    /// Removes the lock file, closes every connection (close frame 1001) and
    /// the listener. Also on Drop; a second call does nothing.
    pub fn stop(&mut self) {
        let Some(accept) = self.accept.take() else { return };
        if fs::read_to_string(&self.lock).is_ok_and(|t| t == self.lock_text) {
            let _ = fs::remove_file(&self.lock);
        }
        let conns: Vec<Arc<Conn>> = {
            let mut m = lock(&self.shared.conns);
            self.shared.stop.store(true, Ordering::SeqCst);
            m.drain().map(|(_, c)| c).collect()
        };
        for c in conns {
            let _ = c.write(&encode(CLOSE, &1001u16.to_be_bytes()));
            c.shutdown();
        }
        // The accept thread is blocked in accept(): a connection wakes it, it
        // sees the flag and drops the listener.
        if TcpStream::connect(("127.0.0.1", self.port)).is_ok() {
            let _ = accept.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `$CLAUDE_CONFIG_DIR/ide`, else `~/.claude/ide`: where Claude Code looks
/// for the lock files of the editors it can connect to.
pub fn default_lock_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("CLAUDE_CONFIG_DIR")
        .map(|d| d.join("ide"))
        .or_else(|| var("HOME").map(|h| h.join(".claude").join("ide")))
}

/// Writes `<dir>/<port>.lock` with mode 0600 through a temporary file, so
/// that Claude Code never reads half of it.
fn write_lock(dir: &Path, port: u16, text: &str) -> io::Result<PathBuf> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let path = dir.join(format!("{port}.lock"));
    let tmp = dir.join(format!(".{port}.lock.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, &path));
    match written {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// A random UUID v4, the token Claude Code sends back in the handshake.
fn uuid4() -> io::Result<String> {
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>, token: Arc<str>, tx: Sender<Event>, waker: Option<Waker>) {
    let mut next = 0u64;
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else {
            // Out of descriptors and the like: do not spin.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        next += 1;
        let (id, shared, token, tx, waker) = (next, shared.clone(), token.clone(), tx.clone(), waker.clone());
        let _ = thread::Builder::new()
            .name(format!("claude-ws-{id}"))
            .spawn(move || serve(stream, id, &shared, &token, &tx, waker.as_ref()));
    }
}

/// One connection: the handshake, then its messages until it closes.
fn serve(stream: TcpStream, id: u64, shared: &Shared, token: &str, tx: &Sender<Event>, waker: Option<&Waker>) {
    let emit = |ev| {
        if tx.send(ev).is_ok() {
            if let Some(w) = waker {
                w();
            }
        }
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let Ok(writer) = stream.try_clone() else { return };
    let conn = Arc::new(Conn(Mutex::new(writer)));
    let mut reader = BufReader::new(stream);
    match handshake(&mut reader, token) {
        Ok(reply) => {
            if conn.write(reply.as_bytes()).is_err() {
                return;
            }
        }
        Err(reply) => {
            if let Some(reply) = reply {
                let _ = conn.write(reply.as_bytes());
            }
            conn.shutdown();
            return;
        }
    }
    let _ = reader.get_ref().set_read_timeout(None);
    {
        let mut conns = lock(&shared.conns);
        if shared.stop.load(Ordering::SeqCst) {
            conn.shutdown();
            return;
        }
        conns.insert(id, conn.clone());
    }
    emit(Event::Connected(id));
    read_messages(&mut reader, &conn, |v| emit(Event::Message(id, v)));
    lock(&shared.conns).remove(&id);
    conn.shutdown();
    emit(Event::Closed(id));
}

/// Reads the HTTP request of the handshake and makes the answer: Ok with the
/// 101, or Err with the refusal to send (None: the client is gone or silent).
fn handshake(r: &mut impl BufRead, token: &str) -> Result<String, Option<&'static str>> {
    let lines = read_head(r).map_err(|e| (e.kind() == io::ErrorKind::InvalidData).then_some(BAD_REQUEST))?;
    let (request, fields) = lines.split_first().ok_or(Some(BAD_REQUEST))?;
    if !request.starts_with("GET ") {
        return Err(Some(BAD_REQUEST));
    }
    // Header names are case-insensitive; a header given twice is one list.
    let mut headers: HashMap<String, String> = HashMap::new();
    for line in fields {
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim();
            headers
                .entry(k.trim().to_ascii_lowercase())
                .and_modify(|old| {
                    old.push_str(", ");
                    old.push_str(v);
                })
                .or_insert_with(|| v.to_string());
        }
    }
    let get = |k: &str| headers.get(k).map(String::as_str);
    // The token first: a client without it learns nothing more.
    if !get(AUTH_HEADER).is_some_and(|t| same(t, token)) {
        return Err(Some(UNAUTHORIZED));
    }
    let upgrade = get("upgrade").is_some_and(|u| u.split(',').any(|p| p.trim().eq_ignore_ascii_case("websocket")));
    let key = get("sec-websocket-key").filter(|k| !k.is_empty());
    let (true, Some(key)) = (upgrade, key) else { return Err(Some(BAD_REQUEST)) };
    let mut reply = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n",
        accept_key(key)
    );
    // Node's `ws` (Claude Code's client) fails the handshake if it offered a
    // subprotocol and none comes back.
    if let Some(p) = get("sec-websocket-protocol").and_then(|p| p.split(',').map(str::trim).find(|p| !p.is_empty())) {
        reply.push_str(&format!("Sec-WebSocket-Protocol: {p}\r\n"));
    }
    reply.push_str("\r\n");
    Ok(reply)
}

/// The request line and the headers, up to the empty line; InvalidData when
/// they are longer than `MAX_HEAD`.
fn read_head(r: &mut impl BufRead) -> io::Result<Vec<String>> {
    let mut lines = Vec::new();
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        let n = r.by_ref().take((MAX_HEAD - total) as u64 + 1).read_until(b'\n', &mut line)?;
        total += n;
        if total > MAX_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "request head too large"));
        }
        if line.last() != Some(&b'\n') {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            return Ok(lines);
        }
        lines.push(text.to_string());
    }
}

/// Compares in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn accept_key(key: &str) -> String {
    base64(&sha1(format!("{key}{GUID}").as_bytes()))
}

struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

enum Bad {
    /// The connection broke or ended.
    Io,
    /// The client broke the protocol: close with this status code.
    Protocol(u16),
}

/// Reads one client frame; `room` is what is left of `MAX_MESSAGE` for a
/// data frame.
fn read_frame(r: &mut impl Read, room: usize) -> Result<Frame, Bad> {
    let mut exact = |buf: &mut [u8]| r.read_exact(buf).map_err(|_| Bad::Io);
    let mut head = [0u8; 2];
    exact(&mut head)?;
    let fin = head[0] & 0x80 != 0;
    let opcode = head[0] & 0x0f;
    // No extension is agreed on (RSV bits), and client frames are masked.
    if head[0] & 0x70 != 0 || head[1] & 0x80 == 0 {
        return Err(Bad::Protocol(1002));
    }
    let len = match head[1] & 0x7f {
        126 => {
            let mut b = [0u8; 2];
            exact(&mut b)?;
            u64::from(u16::from_be_bytes(b))
        }
        127 => {
            let mut b = [0u8; 8];
            exact(&mut b)?;
            u64::from_be_bytes(b)
        }
        n => u64::from(n),
    };
    if opcode >= CLOSE {
        if !fin || len > 125 {
            return Err(Bad::Protocol(1002));
        }
    } else if len > room as u64 {
        return Err(Bad::Protocol(1009));
    }
    let mut mask = [0u8; 4];
    exact(&mut mask)?;
    let mut payload = vec![0u8; len as usize];
    exact(&mut payload)?;
    for (i, b) in payload.iter_mut().enumerate() {
        *b ^= mask[i % 4];
    }
    Ok(Frame { fin, opcode, payload })
}

/// Reads frames until the connection ends, giving each whole text message
/// that is JSON to `emit` (other text is dropped).
fn read_messages(r: &mut impl Read, conn: &Conn, emit: impl Fn(Value)) {
    let close = |code: u16| {
        let _ = conn.write(&encode(CLOSE, &code.to_be_bytes()));
    };
    let mut partial: Option<Vec<u8>> = None;
    loop {
        let room = MAX_MESSAGE - partial.as_ref().map_or(0, Vec::len);
        let f = match read_frame(r, room) {
            Ok(f) => f,
            Err(Bad::Io) => return,
            Err(Bad::Protocol(code)) => {
                close(code);
                return;
            }
        };
        match f.opcode {
            TEXT | CONTINUATION => {
                let message = match (f.opcode, partial.take()) {
                    (TEXT, None) => f.payload,
                    (CONTINUATION, Some(mut m)) => {
                        m.extend_from_slice(&f.payload);
                        m
                    }
                    _ => {
                        close(1002);
                        return;
                    }
                };
                if !f.fin {
                    partial = Some(message);
                    continue;
                }
                let Ok(text) = String::from_utf8(message) else {
                    close(1007);
                    return;
                };
                if let Ok(v) = serde_json::from_str(&text) {
                    emit(v);
                }
            }
            PING => {
                if conn.write(&encode(PONG, &f.payload)).is_err() {
                    return;
                }
            }
            PONG => {}
            CLOSE => {
                // Echo the status code, then the connection is done.
                let _ = conn.write(&encode(CLOSE, f.payload.get(..2).unwrap_or(&[])));
                return;
            }
            BINARY => {
                close(1003);
                return;
            }
            _ => {
                close(1002);
                return;
            }
        }
    }
}

/// One unmasked server frame with the whole payload.
fn encode(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let n = payload.len();
    let mut f = Vec::with_capacity(n + 10);
    f.push(0x80 | opcode);
    if n < 126 {
        f.push(n as u8);
    } else if n <= 0xffff {
        f.push(126);
        f.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        f.push(127);
        f.extend_from_slice(&(n as u64).to_be_bytes());
    }
    f.extend_from_slice(payload);
    f
}

/// SHA-1 (RFC 3174), for the handshake's accept key only.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (o, x) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *o = x.to_be_bytes();
    }
    out
}

/// Standard base64 with padding (encoding only).
fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let byte = |i: usize| u32::from(c.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        let digit = |shift: u32| ABC[((n >> shift) & 63) as usize] as char;
        out.push(digit(18));
        out.push(digit(12));
        out.push(if c.len() > 1 { digit(6) } else { '=' });
        out.push(if c.len() > 2 { digit(0) } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicUsize;

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_vectors() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(hex(&sha1(&vec![b'a'; 1_000_000])), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
    }

    #[test]
    fn base64_vectors() {
        let cases = [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")];
        for (plain, coded) in cases {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        // RFC 6455, 1.3.
        assert_eq!(accept_key(KEY), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn token_is_a_uuid4() {
        let t = uuid4().unwrap();
        assert_eq!(t.len(), 36);
        assert_eq!(t.matches('-').count(), 4);
        assert_eq!(&t[14..15], "4");
        assert!("89ab".contains(&t[19..20]), "{t}");
        assert_ne!(t, uuid4().unwrap());
    }

    fn temp_dir() -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("kiri-claudews-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// A server whose lock dir does not exist yet (start makes it).
    fn server() -> (Server, Receiver<Event>, PathBuf) {
        let root = temp_dir();
        let (s, rx) = Server::start(Some(root.join("ide")), vec![PathBuf::from("/tmp/ws")], None).unwrap();
        (s, rx, root)
    }

    fn next(rx: &Receiver<Event>) -> Event {
        rx.recv_timeout(Duration::from_secs(5)).expect("an event")
    }

    fn upgrade(token: &str) -> String {
        format!("Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\nSec-WebSocket-Version: 13\r\nx-claude-code-ide-authorization: {token}\r\n")
    }

    struct Client(BufReader<TcpStream>);

    impl Client {
        /// Sends the handshake request with these headers; the answer's head.
        fn request(port: u16, headers: &str) -> (Client, String) {
            let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut c = Client(BufReader::new(s));
            write!(c.0.get_mut(), "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}\r\n").unwrap();
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if c.0.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            (c, head)
        }

        fn open(s: &Server) -> Client {
            let (c, head) = Client::request(s.port(), &upgrade(s.token()));
            assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
            c
        }

        /// One masked frame, as a client sends.
        fn send(&mut self, fin: bool, opcode: u8, payload: &[u8]) {
            let mask = [0x12u8, 0x34, 0x56, 0x78];
            let n = payload.len();
            let mut f = vec![if fin { 0x80 } else { 0 } | opcode];
            if n < 126 {
                f.push(0x80 | n as u8);
            } else if n <= 0xffff {
                f.push(0x80 | 126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            } else {
                f.push(0x80 | 127);
                f.extend_from_slice(&(n as u64).to_be_bytes());
            }
            f.extend_from_slice(&mask);
            f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
            self.0.get_mut().write_all(&f).unwrap();
        }

        /// One server frame, which must be final and unmasked.
        fn recv(&mut self) -> (u8, Vec<u8>) {
            let mut head = [0u8; 2];
            self.0.read_exact(&mut head).unwrap();
            assert_eq!(head[0] & 0xf0, 0x80, "a final frame, no RSV bits");
            assert_eq!(head[1] & 0x80, 0, "server frames are not masked");
            let len = match head[1] {
                126 => {
                    let mut b = [0u8; 2];
                    self.0.read_exact(&mut b).unwrap();
                    usize::from(u16::from_be_bytes(b))
                }
                127 => {
                    let mut b = [0u8; 8];
                    self.0.read_exact(&mut b).unwrap();
                    u64::from_be_bytes(b) as usize
                }
                n => usize::from(n),
            };
            let mut payload = vec![0u8; len];
            self.0.read_exact(&mut payload).unwrap();
            (head[0] & 0x0f, payload)
        }

        fn recv_json(&mut self) -> Value {
            let (op, payload) = self.recv();
            assert_eq!(op, TEXT);
            serde_json::from_slice(&payload).unwrap()
        }
    }

    #[test]
    fn handshake_and_messages() {
        let (mut s, rx, root) = server();
        let (mut c, head) = Client::request(s.port(), &format!("{}Sec-WebSocket-Protocol: mcp, other\r\n", upgrade(s.token())));
        assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
        assert!(head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"), "{head}");
        assert!(head.contains("Sec-WebSocket-Protocol: mcp\r\n"), "{head}");
        assert_eq!(next(&rx), Event::Connected(1));
        assert_eq!(s.connections(), 1);

        c.send(true, TEXT, br#"{"a":1}"#);
        assert_eq!(next(&rx), Event::Message(1, json!({"a": 1})));
        // Text that is not JSON is dropped; a fragmented message with a ping
        // between its fragments, which is answered at once.
        c.send(true, TEXT, b"not json");
        c.send(false, TEXT, br#"{"b":"#);
        c.send(true, PING, b"hi");
        assert_eq!(c.recv(), (PONG, b"hi".to_vec()));
        c.send(true, CONTINUATION, b"2}");
        assert_eq!(next(&rx), Event::Message(1, json!({"b": 2})));
        // Longer than 65535 bytes: the 64-bit length.
        let big = "x".repeat(70_000);
        c.send(true, TEXT, json!({ "big": big }).to_string().as_bytes());
        assert_eq!(next(&rx), Event::Message(1, json!({ "big": big })));
        c.send(true, PONG, b"");

        s.send(1, &json!({"c": 3})).unwrap();
        assert_eq!(c.recv_json(), json!({"c": 3}));
        s.broadcast(&json!({ "big": big }));
        assert_eq!(c.recv_json(), json!({ "big": big }));

        c.send(true, CLOSE, &1000u16.to_be_bytes());
        assert_eq!(c.recv(), (CLOSE, 1000u16.to_be_bytes().to_vec()));
        assert_eq!(next(&rx), Event::Closed(1));
        assert_eq!(s.connections(), 0);
        assert!(s.send(1, &json!({})).is_err());
        s.stop();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn refuses_without_the_token() {
        let (s, rx, root) = server();
        let (_, head) = Client::request(s.port(), &upgrade("not-the-token"));
        assert!(head.starts_with("HTTP/1.1 401 "), "{head}");
        let (_, head) = Client::request(s.port(), &format!("Upgrade: websocket\r\nSec-WebSocket-Key: {KEY}\r\n"));
        assert!(head.starts_with("HTTP/1.1 401 "), "{head}");
        let (_, head) = Client::request(s.port(), &format!("x-claude-code-ide-authorization: {}\r\n", s.token()));
        assert!(head.starts_with("HTTP/1.1 400 "), "{head}");
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "no event for a refused client");
        // Header names in any case.
        let headers = upgrade(s.token()).to_uppercase().replace(&s.token().to_uppercase(), s.token()).replace(&KEY.to_uppercase(), KEY);
        let (_c, head) = Client::request(s.port(), &headers);
        assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
        assert_eq!(next(&rx), Event::Connected(4));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn closes_on_protocol_errors() {
        let (s, rx, root) = server();
        let mut c = Client::open(&s);
        assert_eq!(next(&rx), Event::Connected(1));
        // An unmasked client frame.
        c.0.get_mut().write_all(&[0x81, 0x00]).unwrap();
        assert_eq!(c.recv(), (CLOSE, 1002u16.to_be_bytes().to_vec()));
        assert_eq!(next(&rx), Event::Closed(1));
        let mut c = Client::open(&s);
        assert_eq!(next(&rx), Event::Connected(2));
        c.send(true, BINARY, b"\x00");
        assert_eq!(c.recv(), (CLOSE, 1003u16.to_be_bytes().to_vec()));
        assert_eq!(next(&rx), Event::Closed(2));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn lock_file() {
        let (mut s, rx, root) = server();
        let dir = root.join("ide");
        assert_eq!(s.lock_path(), dir.join(format!("{}.lock", s.port())));
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(s.lock_path()).unwrap().permissions().mode() & 0o777, 0o600);
        let lock: Value = serde_json::from_str(&fs::read_to_string(s.lock_path()).unwrap()).unwrap();
        assert_eq!(
            lock,
            json!({
                "pid": std::process::id(),
                "workspaceFolders": ["/tmp/ws"],
                "ideName": "kiri",
                "transport": "ws",
                "runningInWindows": false,
                "authToken": s.token(),
            })
        );
        // Only the lock file is left in the directory (no temporary file).
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        let mut c = Client::open(&s);
        assert_eq!(next(&rx), Event::Connected(1));
        s.stop();
        assert!(!s.lock_path().exists());
        assert_eq!(s.connections(), 0);
        assert_eq!(c.recv(), (CLOSE, 1001u16.to_be_bytes().to_vec()));
        assert_eq!(next(&rx), Event::Closed(1));
        s.stop();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn leaves_a_lock_file_that_is_not_ours() {
        let (s, _rx, root) = server();
        let path = s.lock_path().to_path_buf();
        fs::write(&path, "{}").unwrap();
        drop(s);
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        let _ = fs::remove_dir_all(root);
    }
}
