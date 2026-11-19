//! JSON-lines RPC over a Unix socket (`--listen`), shared with the UI loop.
//!
//! Each connection runs on its own threads and forwards request lines to the
//! thread that owns the `Editor` as `Request`s; that thread hands them to a
//! `Hub`, which answers them and tells subscribers about changes. Keeping the
//! editor on one thread means requests and key presses never interleave
//! within a command.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread;

use crate::editor::Editor;
use crate::rpc;

pub enum Request {
    /// One request line and where to send the reply.
    Rpc(String, Sender<String>),
    /// Send `changed` notifications to this connection from now on.
    Subscribe(Sender<String>),
}

/// Listen on `path` (replacing a stale socket file). Requests are passed to
/// `tx` wrapped by `wrap`, so the owner can mix them with other events.
pub fn spawn_listener<T: Send + 'static>(
    path: PathBuf,
    tx: Sender<T>,
    wrap: fn(Request) -> T,
) -> io::Result<()> {
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            thread::spawn(move || {
                let Ok(mut writer) = stream.try_clone() else { return };
                let (otx, orx) = mpsc::channel::<String>();
                thread::spawn(move || {
                    for line in orx {
                        if writeln!(writer, "{line}").is_err() {
                            break;
                        }
                    }
                });
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let is_sub = line.contains("\"subscribe\"");
                    if tx.send(wrap(Request::Rpc(line, otx.clone()))).is_err() {
                        break;
                    }
                    if is_sub && tx.send(wrap(Request::Subscribe(otx.clone()))).is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok(())
}

/// Answers requests and notifies subscribers when the buffer changes.
#[derive(Default)]
pub struct Hub {
    subscribers: Vec<Sender<String>>,
    /// What was last reported: the current buffer and its version, and a
    /// sum over all buffers (an agent may have changed one that is not on
    /// screen).
    last_seen: Option<(usize, u64, u64)>,
}

impl Hub {
    pub fn handle(&mut self, ed: &mut Editor, req: Request) {
        match req {
            Request::Rpc(line, reply) => {
                if let Some(resp) = rpc::handle_line(ed, &line) {
                    let _ = reply.send(resp);
                }
            }
            Request::Subscribe(s) => self.subscribers.push(s),
        }
    }

    /// Call after a batch of events: sends `changed` if the current buffer
    /// or the version of any buffer changed since the last call.
    pub fn notify(&mut self, ed: &Editor) {
        let all = ed.bufs.iter().fold(0u64, |acc, b| acc.wrapping_add((b.id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ b.version));
        let seen = (ed.buf().id, ed.buf().version, all);
        if self.last_seen != Some(seen) && !self.subscribers.is_empty() {
            let n = rpc::notification(ed);
            self.subscribers.retain(|s| s.send(n.clone()).is_ok());
        }
        self.last_seen = Some(seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    struct Client {
        w: UnixStream,
        r: BufReader<UnixStream>,
    }

    impl Client {
        fn connect(path: &std::path::Path) -> Client {
            let w = UnixStream::connect(path).unwrap();
            w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let r = BufReader::new(w.try_clone().unwrap());
            Client { w, r }
        }

        fn send(&mut self, v: Value) {
            writeln!(self.w, "{v}").unwrap();
        }

        fn recv(&mut self) -> Value {
            let mut line = String::new();
            self.r.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        }
    }

    /// Two clients on one session: one edits, the other subscribes, and a
    /// stale `if_version` is refused (the flow of tools/agents_demo.py).
    #[test]
    fn socket_session() {
        // Short path: macOS limits Unix socket paths to 104 bytes.
        let path = PathBuf::from(format!("/tmp/kiri-test-{}.sock", std::process::id()));
        let (tx, rx) = mpsc::channel::<Request>();
        spawn_listener(path.clone(), tx, |r| r).unwrap();

        // The editor thread: what the UI loop does, minus the terminal.
        let editor = thread::spawn(move || {
            let mut ed = Editor::new();
            ed.bufs[0] = Buffer::from_text("a\nb");
            let mut hub = Hub::default();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ed.quit && Instant::now() < deadline {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(req) => hub.handle(&mut ed, req),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                hub.notify(&ed);
            }
            ed.buf().contents()
        });

        let mut a = Client::connect(&path);
        let mut b = Client::connect(&path);
        b.send(json!({"id": 1, "method": "subscribe"}));
        assert!(b.recv()["result"].is_object());
        a.send(json!({"id": 1, "method": "state"}));
        let v0 = a.recv()["result"]["version"].as_u64().unwrap();

        a.send(json!({"id": 2, "method": "set_lines", "params": {"start": 0, "end": 1, "lines": ["A"], "if_version": v0}}));
        let v1 = a.recv()["result"]["version"].as_u64().unwrap();
        assert_ne!(v0, v1);
        // B hears about it, with the new state.
        let n = b.recv();
        assert_eq!(n["method"], "changed");
        assert_eq!(n["params"]["version"].as_u64(), Some(v1));

        // B edits with the version it had: refused.
        b.send(json!({"id": 2, "method": "insert", "params": {"at": {"line": 0, "col": 0}, "text": "x", "if_version": v0}}));
        let r = b.recv();
        assert_eq!(r["id"], 2);
        assert_eq!(r["error"]["code"], 409);
        // Out of range: refused, not clamped.
        b.send(json!({"id": 3, "method": "insert", "params": {"at": {"line": 9, "col": 0}, "text": "x"}}));
        assert_eq!(b.recv()["error"]["code"], 400);

        a.send(json!({"id": 3, "method": "quit", "params": {"force": true}}));
        a.recv();
        assert_eq!(editor.join().unwrap(), "A\nb\n");
        let _ = std::fs::remove_file(&path);
    }
}
