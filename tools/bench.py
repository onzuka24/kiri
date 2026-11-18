"""Benchmark kiri against Vim and Neovim (all without user config).

usage: python3 tools/bench.py target/release/kiri <work dir>
Generates a ~79MB / 1M-line file in <work dir>. Reports median wall time and
max RSS (/usr/bin/time -l, macOS). The TUI timing at the end includes Vim /
Neovim waiting for terminal query replies that the PTY never sends, so it is
not a fair comparison.
"""
import os, pty, re, select, shutil, statistics, struct, fcntl, termios, subprocess, sys, time
# Resolve before chdir: accepts a relative path or a name on PATH.
KIRI, D = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1]), sys.argv[2]
os.chdir(D)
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
    times, rss = [], []
    for _ in range(n):
        if prep: prep()
        t = time.perf_counter()
        r = subprocess.run(["/usr/bin/time", "-l"] + argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        times.append(time.perf_counter() - t)
        m = re.search(r"(\d+)\s+maximum resident set size", r.stderr)
        rss.append(int(m.group(1)) / 1e6 if m else float("nan"))
    return statistics.median(times), statistics.median(rss)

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
results = {}
for name, mk, prep, n in cases:
    row = []
    for en, base, q in eds:
        t, r = measure(mk(base, q), prep, n)
        row.append((t, r)); results[(name, en)] = (t, r)
    print(f"{name:<38} " + "".join(f"{t*1000:>9.0f}ms {r:>5.0f}MB" for t, r in row))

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
