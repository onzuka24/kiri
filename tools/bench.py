"""Benchmark kiri against Vim and Neovim (all without user config).

usage: python3 tools/bench.py target/release/kiri <work dir> [--ai]
With --ai only the path that AI agents use is measured (`--embed`: start to
quit, one RPC round trip, memory), which takes a few seconds. Without it
that comes last. Generates a ~79MB / 1M-line file in <work dir>. Reports median wall time and
max RSS (/usr/bin/time -l, macOS), and the peak memory footprint of starting
and quitting and of the AI path: the budget of #10 is in the footprint. Max RSS
also counts the pages of the binary that were read in (clean and shared, which
macOS drops when memory is short), so it grows with the binary alone: from
1.86MB to 2.51MB for starting and quitting between the first commit and
2026-11-25, while the footprint went from 1.12MB to 1.20MB. The TUI timing at the end includes Vim /
Neovim waiting for terminal query replies that the PTY never sends, so it is
not a fair comparison.
"""
import json, os, pty, re, select, shutil, statistics, struct, fcntl, termios, subprocess, sys, time
# Resolve before chdir: accepts a relative path or a name on PATH.
KIRI, D = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1]), sys.argv[2]
os.chdir(D)

def mem(stderr):
    """Max RSS and peak memory footprint (MB) from `/usr/bin/time -l`."""
    get = lambda name: (m := re.search(rf"(\d+)\s+{name}", stderr)) and int(m.group(1)) / 1e6 or float("nan")
    return get("maximum resident set size"), get("peak memory footprint")

def ai_path():
    """The path agents use (#52): `kiri --embed` from start to quit, one RPC
    round trip (an edit or a read of 20 lines in a 1000-line buffer), and
    the most memory a session of 2000 calls takes."""
    quit = json.dumps({"id": 1, "method": "quit", "params": {"force": True}}) + "\n"
    def start_quit():
        t = time.perf_counter()
        subprocess.run([KIRI, "--embed"], input=quit, stdout=subprocess.DEVNULL, text=True)
        return (time.perf_counter() - t) * 1000
    starts = sorted(start_quit() for _ in range(40))
    def request(i):
        if i == 0: return ("set_lines", {"start": 0, "end": 1, "lines": [f"line {k}" for k in range(1000)]})
        return ("edit", {"start": {"line": 10, "col": 0}, "end": {"line": 10, "col": 1}, "text": f"x{i % 10}"}) if i % 2 else ("get_lines", {"start": 0, "end": 20})
    p = subprocess.Popen([KIRI, "--embed"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    lat = []
    for i in range(2001):
        m, params = request(i)
        t = time.perf_counter()
        p.stdin.write(json.dumps({"id": i, "method": m, "params": params}) + "\n"); p.stdin.flush()
        p.stdout.readline()
        lat.append((time.perf_counter() - t) * 1e6)
    p.stdin.write(quit); p.stdin.flush(); p.wait()
    lat = sorted(lat[1:])
    # The same session again under time(1), for the memory.
    script = "".join(json.dumps({"id": i, "method": m, "params": q}) + "\n" for i, (m, q) in ((i, request(i)) for i in range(2001))) + quit
    r = subprocess.run(["/usr/bin/time", "-l", KIRI, "--embed"], input=script, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    rss, foot = mem(r.stderr)
    print("\nAI から使う経路 (kiri --embed)")
    print(f"  起動→終了            中央値 {statistics.median(starts):5.1f}ms  (90% が {starts[int(len(starts) * 0.9)]:.1f}ms 以内)")
    print(f"  RPC の 1 往復         中央値 {statistics.median(lat):5.0f}µs  (99% が {lat[int(len(lat) * 0.99)]:.0f}µs 以内)")
    print(f"  メモリ (2000 往復)     footprint {foot:4.2f}MB  (最大 RSS {rss:.1f}MB)")
    print(f"  release バイナリ      {os.path.getsize(KIRI) / 1e6:5.1f}MB")

if "--ai" in sys.argv:
    ai_path()
    sys.exit(0)
BIG = "big.txt"
if not os.path.exists(BIG):
    with open(BIG, "w") as f:
        for i in range(1_000_000):
            f.write(f"line {i}: the quick brown fox foo jumps over the lazy dog {i * 7} 日本語\n")
SMALL = "small.txt"; open(SMALL, "w").write("".join(f"row {i} foo bar\n" for i in range(200_000)))
size_mb = os.path.getsize(BIG) / 1e6

VIM = ["vim", "-u", "NONE", "-i", "NONE", "-N", "-n", "-es"]
NVIM = ["nvim", "--clean", "--headless", "-n"]
KI = [KIRI, "--headless", "--clean"]
def cmd(base, cmds, f):
    out = list(base)
    for c in cmds: out += ["-c", c]
    return out + ([f] if f else [])

def measure(argv, prep=None, n=5):
    times, rss, foot = [], [], []
    for _ in range(n):
        if prep: prep()
        t = time.perf_counter()
        r = subprocess.run(["/usr/bin/time", "-l"] + argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        times.append(time.perf_counter() - t)
        m, f = mem(r.stderr)
        rss.append(m); foot.append(f)
    return statistics.median(times), statistics.median(rss), statistics.median(foot)

def copy_big(): shutil.copy(BIG, "work.txt")
def copy_small(): shutil.copy(SMALL, "work.txt")
cases = [
    ("起動→終了 (ファイルなし)", lambda ed, q: cmd(ed, [q], None), None, 15),
    (f"{size_mb:.0f}MB/100万行を開いて終了", lambda ed, q: cmd(ed, [q], BIG), None, 5),
    ("100万行 :%s/foo/bar/g + 保存", lambda ed, q: cmd(ed, ["%s/foo/bar/g", "w", q], "work.txt"), copy_big, 3),
    ("100万行 :g/7 日/d + 保存", lambda ed, q: cmd(ed, ["g/7 日/d", "w", q], "work.txt"), copy_big, 3),
    ("100万行 G→gg→/pattern 末尾まで検索", lambda ed, q: cmd(ed, ["norm G", "norm gg", "/line 999999:", q], BIG), None, 3),
    ("20万行 :%norm A; (コマンド20万回)", lambda ed, q: cmd(ed, ["%norm A;", "w", q], "work.txt"), copy_small, 3),
    ("20万行 :%sort! + 保存", lambda ed, q: cmd(ed, ["%sort!", "w", q], "work.txt"), copy_small, 3),
]
eds = [("kiri", KI, "qa!"), ("vim", VIM, "qa!"), ("nvim", NVIM, "qa!")]
print(f"{'ケース':<38} " + "".join(f"{n:>18}" for n, _, _ in eds))
results, feet = {}, {}
for name, mk, prep, n in cases:
    row = []
    for en, base, q in eds:
        t, r, f = measure(mk(base, q), prep, n)
        row.append((t, r)); results[(name, en)] = (t, r); feet[(name, en)] = f
    print(f"{name:<38} " + "".join(f"{t*1000:>9.0f}ms {r:>5.0f}MB" for t, r in row))
print(f"{'起動→終了の footprint (#10 の予算)':<38} " + "".join(f"{feet[(cases[0][0], en)]:>16.2f}MB" for en, _, _ in eds))

# correctness cross-check: substitution outputs identical
outs = {}
for en, base, q in eds:
    copy_big(); subprocess.run(cmd(base, ["%s/foo/bar/g", "w", q], "work.txt"), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    outs[en] = open("work.txt", "rb").read()
print("\n:%s 結果のバイト一致 kiri==vim:", outs["kiri"] == outs["vim"], " kiri==nvim:", outs["kiri"] == outs["nvim"])

# TUI: spawn in a PTY, quit immediately, measure until exit
def tui(argv, n=10):
    ts = []
    for _ in range(n):
        t = time.perf_counter()
        pid, fd = pty.fork()
        if pid == 0:
            os.environ["TERM"] = "xterm-256color"; os.execvp(argv[0], argv)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 160, 0, 0))
        os.write(fd, b":qa!\r")
        while True:
            try:
                if select.select([fd], [], [], 0.05)[0]: os.read(fd, 65536)
            except OSError: break
            p, _ = os.waitpid(pid, os.WNOHANG)
            if p: break
        ts.append(time.perf_counter() - t)
        try: os.close(fd)
        except OSError: pass
    return statistics.median(ts)
print("\nTUI 起動→描画→:qa! (160x50, 20万行ファイル)")
for en, argv in [("kiri", [KIRI, "--clean", SMALL]), ("vim", ["vim", "-u", "NONE", "-i", "NONE", "-N", "-n", SMALL]), ("nvim", ["nvim", "--clean", "-n", SMALL])]:
    print(f"  {en:<5} {tui(argv)*1000:6.0f}ms")
ai_path()
