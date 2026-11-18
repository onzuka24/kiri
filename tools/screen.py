"""Show kiri's real screen: run it in a pseudo-terminal, type keys, print what
a terminal would display (emulated by pyte) after each step.

usage: python3 tools/screen.py [--size 80x24] target/release/kiri [file ...] -- KEYS [KEYS ...]

Each KEYS argument is one step, in Vim notation (`<C-w>s`, `ihi<Esc>`, `:q<CR>`).
The screen is printed before the first step and after each one. Not run in CI
(it needs pyte); the snapshot tests in tests/screen.rs cover the frame itself.
pyte goes into a virtual environment of its own, e.g.:

    python3 -m venv /tmp/kiri-venv && /tmp/kiri-venv/bin/pip install pyte
    /tmp/kiri-venv/bin/python tools/screen.py target/release/kiri src/main.rs -- '<C-w>v' ':q<CR>'
"""
import argparse, fcntl, os, pty, re, select, shutil, struct, sys, termios, time

try:
    import pyte
except ImportError:
    sys.exit(__doc__.split("\n\n", 1)[1] + "\npyte is not installed (see above).")

NAMES = {"esc": "\x1b", "cr": "\r", "enter": "\r", "bs": "\x7f", "tab": "\t", "lt": "<", "space": " ",
         "up": "\x1b[A", "down": "\x1b[B", "right": "\x1b[C", "left": "\x1b[D"}

def to_bytes(keys):
    def one(m):
        name = m.group(1).lower()
        if name in NAMES:
            return NAMES[name]
        if name.startswith("c-") and len(name) == 3:
            return chr(ord(name[2]) & 0x1f)
        return m.group(0)
    return re.sub(r"<([^<>]+)>", one, keys).encode()

def main():
    ap = argparse.ArgumentParser(usage=__doc__.split("\n\n")[1].strip())
    ap.add_argument("--size", default="80x24")
    ap.add_argument("kiri")
    ap.add_argument("files", nargs="*")
    argv = sys.argv[1:]
    steps = []
    if "--" in argv:
        i = argv.index("--")
        argv, steps = argv[:i], argv[i + 1:]
    opts = ap.parse_args(argv)
    w, h = map(int, opts.size.split("x"))
    kiri = os.path.abspath(shutil.which(opts.kiri) or opts.kiri)

    pid, fd = pty.fork()
    if pid == 0:
        os.environ["TERM"] = "xterm-256color"
        os.execv(kiri, [kiri, "--clean"] + opts.files)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", h, w, 0, 0))
    screen = pyte.Screen(w, h)
    stream = pyte.ByteStream(screen)

    def pump(t):
        end = time.time() + t
        while time.time() < end:
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    stream.feed(os.read(fd, 65536))
                except OSError:
                    return

    def show(title):
        print(f"=== {title}  (cursor: row {screen.cursor.y}, col {screen.cursor.x})")
        for i, line in enumerate(screen.display):
            print(f"{i:2}|{line}|")

    pump(0.8)
    show("start")
    for st in steps:
        os.write(fd, to_bytes(st))
        pump(0.4)
        show(st)
    os.write(fd, to_bytes("<Esc>:qa!<CR>"))
    pump(0.3)

if __name__ == "__main__":
    main()
