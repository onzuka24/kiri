"""Minimal msgpack-RPC client for `nvim --embed`, enough for tools/vim_compat.py.

Written out here so the tests need nothing beyond the Python standard library.
"""
import os, select, struct, subprocess

def pack(o):
    if o is None: return b"\xc0"
    if o is True: return b"\xc3"
    if o is False: return b"\xc2"
    if isinstance(o, int):
        if 0 <= o < 128: return bytes([o])
        if -32 <= o < 0: return struct.pack("b", o)
        return b"\xd3" + struct.pack(">q", o)
    if isinstance(o, str):
        b = o.encode()
        if len(b) < 32: return bytes([0xa0 | len(b)]) + b
        return b"\xdb" + struct.pack(">I", len(b)) + b
    if isinstance(o, (list, tuple)):
        return b"\xdd" + struct.pack(">I", len(o)) + b"".join(pack(x) for x in o)
    if isinstance(o, dict):
        return b"\xdf" + struct.pack(">I", len(o)) + b"".join(pack(k) + pack(v) for k, v in o.items())
    raise TypeError(type(o))

class Reader:
    """Reads msgpack objects from a pipe, giving up after `timeout` seconds."""

    def __init__(self, fd, timeout):
        self.fd, self.timeout, self.buf = fd, timeout, b""

    def read(self, n):
        while len(self.buf) < n:
            if not select.select([self.fd], [], [], self.timeout)[0]:
                raise TimeoutError("no reply from nvim")
            chunk = os.read(self.fd, 65536)
            if not chunk:
                raise EOFError
            self.buf += chunk
        b, self.buf = self.buf[:n], self.buf[n:]
        return b
    def obj(self):
        t = self.read(1)[0]
        r = self.read
        if t <= 0x7f: return t
        if t >= 0xe0: return t - 0x100
        if 0xa0 <= t <= 0xbf: return r(t & 0x1f).decode("utf-8", "replace")
        if 0x90 <= t <= 0x9f: return [self.obj() for _ in range(t & 0x0f)]
        if 0x80 <= t <= 0x8f: return {self.obj(): self.obj() for _ in range(t & 0x0f)}
        fixed = {0xcc: ">B", 0xcd: ">H", 0xce: ">I", 0xcf: ">Q", 0xd0: ">b", 0xd1: ">h", 0xd2: ">i", 0xd3: ">q", 0xca: ">f", 0xcb: ">d"}
        if t in fixed:
            fmt = fixed[t]; return struct.unpack(fmt, r(struct.calcsize(fmt)))[0]
        if t == 0xc0: return None
        if t in (0xc2, 0xc3): return t == 0xc3
        lens = {0xd9: ">B", 0xda: ">H", 0xdb: ">I", 0xc4: ">B", 0xc5: ">H", 0xc6: ">I",
                0xdc: ">H", 0xdd: ">I", 0xde: ">H", 0xdf: ">I", 0xc7: ">B", 0xc8: ">H", 0xc9: ">I"}
        if t in lens:
            fmt = lens[t]; n = struct.unpack(fmt, r(struct.calcsize(fmt)))[0]
            if t in (0xd9, 0xda, 0xdb): return r(n).decode(errors="replace")
            if t in (0xc4, 0xc5, 0xc6): return r(n)
            if t in (0xdc, 0xdd): return [self.obj() for _ in range(n)]
            if t in (0xde, 0xdf): return {self.obj(): self.obj() for _ in range(n)}
            return ("ext", r(1)[0], r(n))
        ext = {0xd4: 1, 0xd5: 2, 0xd6: 4, 0xd7: 8, 0xd8: 16}
        if t in ext:
            return ("ext", r(1)[0], r(ext[t]))
        raise ValueError(f"msgpack type 0x{t:02x}")

class Nvim:
    """`Nvim(["nvim", "--embed", "--headless", ...])`; `request` raises
    RuntimeError with Neovim's error on failure."""

    def __init__(self, args, timeout=10, cwd=None):
        self.p = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=cwd)
        self.rd = Reader(self.p.stdout.fileno(), timeout)
        self.id = 0
    def request(self, method, *params):
        self.id += 1
        self.p.stdin.write(pack([0, self.id, method, list(params)])); self.p.stdin.flush()
        while True:
            m = self.rd.obj()
            # Skip notifications (type 2); there are no requests from Nvim.
            if m[0] == 1 and m[1] == self.id:
                if m[2] is not None: raise RuntimeError(m[2])
                return m[3]
    def close(self):
        try: self.p.stdin.close()
        except OSError: pass
        try: self.p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.p.kill(); self.p.wait()


def screen(path, keys, width=40, height=12, rc=None):
    """Neovim's screen after `keys` (typed, as nvim_input takes them) on
    `path`: the rows as text, and the cursor's (row, column) on the screen."""
    nv = Nvim(["nvim", "--clean", "--embed"] + (["-u", rc] if rc else []) + [path])
    try:
        nv.request("nvim_ui_attach", width, height, {})
        nv.request("nvim_input", keys)
        ev = lambda e: nv.request("nvim_eval", e)
        rows = ["".join(ev(f"screenstring({r}, {c})") or " " for c in range(1, width + 1)) for r in range(1, height + 1)]
        return rows, (ev("screenrow()"), ev("screencol()"))
    finally:
        nv.close()


if __name__ == "__main__":
    # python3 tools/nvim_rpc.py FILE KEYS [WIDTHxHEIGHT] [KIRIRC]: print Neovim's
    # screen (to compare kiri's drawing with), e.g. KEYS "zMjzo" with a kirirc
    # that sets 'foldmethod'.
    import sys
    a = sys.argv[1:]
    if len(a) < 2:
        sys.exit("usage: nvim_rpc.py FILE KEYS [WIDTHxHEIGHT] [KIRIRC]")
    w, h = (int(x) for x in (a[2] if len(a) > 2 else "40x12").split("x"))
    rows, cur = screen(a[0], a[1], w, h, a[3] if len(a) > 3 else None)
    for r in rows:
        print("|" + r + "|")
    print("cursor", cur)
