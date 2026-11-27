"""Tests for tools/kiri_chat.py, the chat room (#163).

usage: python3 tools/kiri_chat_test.py target/release/kiri
Starts kiri with a screen (a PTY) and `--listen` in a temporary directory,
and members whose `claude` is a stand-in: it notes how it was run (the
arguments, the directory, whether KIRI_SOCKET was there, the prompt) and
answers what the test put in its queue (`pass` when it is empty). Every wait
of the members is shrunk by `--pace`, but for the one that types slowly.

It checks that a member speaks into a room it made, answers the person's
paragraph, passes, writes above the paragraph the person is typing (the
person types on) and answers it only once it is done, is named "（入力中）"
while it types, thinks again when someone speaks meanwhile and gives up the
third time, stops at its budget, at --max-messages, when Claude says leave
and at /close, goes on in a room closed before, and that `room` starts one
member for each section of a cast file, each with its model.

Exits 1 if a check fails. Some 20 seconds.
"""
import json, os, pty, select, shlex, shutil, signal, socket, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
TOOLS = os.path.dirname(os.path.abspath(__file__))
CHAT = os.path.join(TOOLS, "kiri_chat.py")
sys.path.insert(0, TOOLS)
from kiri_chat import TYPING, Room, drafting, place  # noqa: E402

failures = []


def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")


def until(pred, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        got = pred()
        if got:
            return got
        time.sleep(0.03)
    return pred()


class Conn:
    """A plain RPC client on the session's socket."""
    def __init__(self, name, role="agent"):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect("k.sock")
        self.r, self.w = self.s.makefile("r", encoding="utf-8"), self.s.makefile("w", encoding="utf-8")
        self.n = 0
        self.call("hello", name=name, role=role)

    def call(self, method, **params):
        self.n += 1
        self.w.write(json.dumps({"id": self.n, "method": method, "params": params}) + "\n")
        self.w.flush()
        while True:
            msg = json.loads(self.r.readline())
            if msg.get("id") == self.n:
                if "error" in msg:
                    raise RuntimeError(msg["error"]["message"])
                return msg["result"]


class Member:
    """A kiri_chat.py process; its output is read on a thread."""
    def __init__(self, what, room, *args, name=None, pace="0.01"):
        who = [] if name is None else ["--name", name]
        self.p = subprocess.Popen([sys.executable, CHAT, what, room, *who, "--socket", "k.sock", "--pace", pace,
                                   "--cmd", f"{shlex.quote(sys.executable)} {shlex.quote(FAKE)}", *args],
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.out = []
        threading.Thread(target=lambda: [self.out.append(x) for x in self.p.stdout], daemon=True).start()

    def ended(self, timeout=10):
        try:
            self.p.wait(timeout=timeout)
            return True
        except subprocess.TimeoutExpired:
            return False

    def said(self, text):
        return any(text in x for x in self.out)


work = os.path.realpath(tempfile.mkdtemp(prefix="kchat-"))
aside = os.path.realpath(tempfile.mkdtemp(prefix="kchat-claude-"))
os.chdir(work)
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
os.environ.pop("KIRI_SOCKET", None)   # given by a kiri this runs under (#108): not ours
FAKE = os.path.join(aside, "claude")
open(FAKE, "w").write(f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
prompt = sys.stdin.read()
system = args[args.index("--system-prompt") + 1]
name = system.split("「", 1)[1].split("」", 1)[0]
with open({os.path.join(aside, "calls")!r}, "a") as f:
    f.write(json.dumps({{"name": name, "args": args, "cwd": os.getcwd(), "socket": "KIRI_SOCKET" in os.environ,
                        "prompt": prompt}}, ensure_ascii=False) + "\\n")
q = os.path.join({aside!r}, name + ".jsonl")
answers = [json.loads(x) for x in open(q)] if os.path.exists(q) else []
a = answers.pop(0) if answers else {{"action": "pass"}}
open(q, "w").write("".join(json.dumps(x, ensure_ascii=False) + "\\n" for x in answers))
cost = a.pop("cost", 0.001)
print(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "total_cost_usd": cost,
                  "structured_output": a}}, ensure_ascii=False))
""")
os.chmod(FAKE, 0o755)


def answer(name, *answers):
    with open(os.path.join(aside, name + ".jsonl"), "a") as f:
        for a in answers:
            f.write(json.dumps(a, ensure_ascii=False) + "\n")


def calls(name=None):
    path = os.path.join(aside, "calls")
    got = [json.loads(x) for x in open(path, encoding="utf-8")] if os.path.exists(path) else []
    return [c for c in got if name is None or c["name"] == name]


def arg(c, flag):
    a = c["args"]
    return a[a.index(flag) + 1] if flag in a else None


pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"
    os.execv(KIRI, [KIRI, "--clean", "--listen", "k.sock"])


def reader():   # a terminal always reads what is drawn
    while True:
        try:
            if select.select([fd], [], [], 0.1)[0] and not os.read(fd, 65536):
                return
        except OSError:
            return


threading.Thread(target=reader, daemon=True).start()
until(lambda: os.path.exists("k.sock"), 5)
obs = Conn("observer", "viewer")
ben = Conn("ベン")
ROOM = os.path.join(work, ".kiri", "chat", "test.md")


def lines(path=ROOM):
    return obs.call("get_text", path=path)["text"].split("\n")


def room(path=ROOM):
    return Room(lines(path), "人")


def post(name, text, path=ROOM):
    """Says `text` as `name` (as the person, without a name) the way a member does: above the draft."""
    message = f"### {name} 12:00\n{text}" if name else text
    while True:
        st = ben.call("state")
        got = ben.call("get_text", path=path)
        ls = got["text"].split("\n")
        draft = None
        if st["mode"] in TYPING and st["path"] and os.path.realpath(os.path.join(st["cwd"], st["path"])) == path:
            draft = drafting(ls, st["cursor"]["line"])
        line, col, ins = place(ls, draft, message)
        at = {"line": line, "col": col}
        try:
            ben.call("edit", path=path, start=at, end=at, text=ins, expect="", if_version=got["version"])
            return
        except RuntimeError as e:
            if "conflict" not in str(e):
                raise


def names():
    return sorted(a["name"] for a in obs.call("agents")["agents"] if a.get("role") == "agent" and a.get("name"))


# ---- a member makes the room and speaks --------------------------------------
answer("アキ", {"action": "speak", "text": "はじめまして、アキです。"})
aki = Member("join", "test", "--persona", "明るい人", "--topic", "猫と犬、どちらが好き？", name="アキ")
until(lambda: ("アキ", "はじめまして、アキです。") in room().messages)
check("the room was made", open(ROOM, encoding="utf-8").read().split("\n### ")[0], "# test\n\n猫と犬、どちらが好き？\n")
r = room()
check("the room's name and topic", (r.title, r.topic), ("test", "猫と犬、どちらが好き？"))
check("the first message", r.messages, [("アキ", "はじめまして、アキです。")])
check("saved", until(lambda: "はじめまして" in open(ROOM, encoding="utf-8").read()) is True, True)
c = calls("アキ")[0] if calls("アキ") else {"args": [], "prompt": "", "cwd": "", "socket": None}
check("claude: no KIRI_SOCKET", c["socket"], False)
check("claude: not in the room's directory", c["cwd"].startswith(work), False)
check("claude: no tools", arg(c, "--tools"), "")
check("claude: no MCP servers", "--strict-mcp-config" in c["args"], True)
check("claude: the default model", arg(c, "--model"), "haiku")
check("claude: the whole budget", arg(c, "--max-budget-usd"), "0.50")
check("claude: an answer of a shape", json.loads(arg(c, "--json-schema") or "{}").get("required"), ["action"])
check("claude: the persona", "明るい人" in (arg(c, "--system-prompt") or ""), True)
check("claude: the topic", "お題: 猫と犬、どちらが好き？" in c["prompt"], True)
check("a member is an agent by its name", "アキ" in names(), True)

# ---- the person's paragraph -----------------------------------------------------
answer("アキ", {"action": "speak", "text": "犬派です！"})
post(None, "私は猫派かな。")
until(lambda: ("アキ", "犬派です！") in room().messages)
check("the person's paragraph", room().messages[-2:], [("人", "私は猫派かな。"), ("アキ", "犬派です！")])
check("claude: given the person's paragraph", "[人] 私は猫派かな。" in calls("アキ")[-1]["prompt"], True)

# ---- pass ------------------------------------------------------------------------
n = len(calls("アキ"))
post("ベン", "どっちも好き。")
until(lambda: len(calls("アキ")) > n)
time.sleep(0.3)
check("a pass: asked", len(calls("アキ")), n + 1)
check("a pass: nothing said", room().messages[-1], ("ベン", "どっちも好き。"))

# ---- the person's draft: messages go above it --------------------------------------
obs.call("open", path=ROOM)
st = obs.call("keys", keys="Go<CR>書きかけ")
check("the person types", (st["mode"], lines()[-1]), ("INSERT", "書きかけ"))
answer("アキ", {"action": "speak", "text": "上に入ります。"})
n = len(calls("アキ"))
post("ベン", "ねえアキ。")
until(lambda: ("アキ", "上に入ります。") in room().messages)
ls = lines()
check("above the draft", ["### アキ" if x.startswith("### アキ ") else x for x in ls[-7:]],
      ["### ベン 12:00", "ねえアキ。", "", "### アキ", "上に入ります。", "", "書きかけ"])
check("the draft is not answered", any("書きかけ" in c["prompt"] for c in calls("アキ")[n:]), False)
st = obs.call("state")
check("the person goes on typing", (st["mode"], st["cursor"]), ("INSERT", {"line": len(ls) - 1, "col": 4}))
obs.call("keys", keys="です")
check("typed on", lines()[-1], "書きかけです")
n = len(calls("アキ"))
obs.call("keys", keys="<Esc>")
until(lambda: len(calls("アキ")) > n)
check("the draft done: answered", any("[人] 書きかけです" in c["prompt"] for c in calls("アキ")[n:]), True)

# ---- typing, and thinking again ------------------------------------------------
answer("ユキ", {"action": "speak", "text": "これはユキの長い発言です。打つのに時間がかかります。"},
       {"action": "speak", "text": "直したユキの発言。"})
yuki = Member("join", "test", "--persona", "静か", "--cps", "10", "--delay", "0", name="ユキ", pace="1")
check("typing: named so", until(lambda: "ユキ（入力中）" in names(), 5) is True, True)
post("ベン", "割り込み。")
until(lambda: ("ユキ", "直したユキの発言。") in room().messages, 8)
check("thought again: the new text", room().messages[-1], ("ユキ", "直したユキの発言。"))
again = calls("ユキ")[1:2]
check("thought again: given what came", bool(again) and "[ベン] 割り込み。" in again[0]["prompt"]
      and "これはユキの長い発言です" in again[0]["prompt"], True)
check("typing: named back", until(lambda: "ユキ" in names() and "ユキ（入力中）" not in names(), 3) is True, True)

# ---- the third time it gives up --------------------------------------------------
long = "長い長い長い長い長い長い長い長い長い発言"
answer("ユキ", *[{"action": "speak", "text": long}] * 3)
n = len(calls("ユキ"))
post("ベン", "次の話。")
until(lambda: "ユキ（入力中）" in names(), 5)
for k in range(3):
    post("ベン", f"割{k + 1}。")
    if k < 2:
        until(lambda: len(calls("ユキ")) > n + 1 + k, 3)
check("gives up", until(lambda: yuki.said("gives up"), 5), True)
check("gives up: asked twice again", len(calls("ユキ")), n + 3)
check("gives up: nothing said", any(m == ("ユキ", long) for m in room().messages), False)

# ---- the budget, --max-messages, leave --------------------------------------------
answer("ケン", {"action": "speak", "text": "ケンです。", "cost": 0.3}, {"action": "speak", "text": "ケン二度目。", "cost": 0.3})
ken = Member("join", "test", "--persona", "疑い深い", name="ケン")
until(lambda: ("ケン", "ケンです。") in room().messages)
post("ベン", "ケンさん？")
until(lambda: ("ケン", "ケン二度目。") in room().messages)
post("ベン", "まだいる？")
check("the budget: ends", ken.ended(), True)
check("the budget: says so", ken.said("budget"), True)
check("the budget: the rest for each call", [arg(c, "--max-budget-usd") for c in calls("ケン")], ["0.50", "0.20"])
answer("ミナ", {"action": "speak", "text": "ミナです。"})
mina = Member("join", "test", "--persona", "短い", "--max-messages", "1", name="ミナ")
check("--max-messages: ends", mina.ended(), True)
check("--max-messages: said one", ("ミナ", "ミナです。") in room().messages, True)
answer("アキ", {"action": "leave"})
post("ベン", "アキ、帰る？")
check("leave: ends", aki.ended(), True)

# ---- /close, and the room again ----------------------------------------------------
post(None, "/close")
check("/close: ends", yuki.ended(), True)
check("/close: the file stays", os.path.exists(ROOM), True)
answer("ソラ", {"action": "speak", "text": "続きから。"})
sora = Member("join", "test", "--persona", "詩人", name="ソラ")
until(lambda: ("ソラ", "続きから。") in room().messages)
check("again: goes on", room().messages[-1], ("ソラ", "続きから。"))
check("again: knows what was said", "[アキ] はじめまして、アキです。" in calls("ソラ")[0]["prompt"], True)
post(None, "/close")
check("again: /close", sora.ended(), True)

# ---- room --cast -------------------------------------------------------------------
cast = os.path.join(aside, "cast.md")
open(cast, "w").write("# 配役\n\n## イチ\nmodel: sonnet\n一番手。\n\n## ニイ\n二番手。\n")
answer("イチ", {"action": "speak", "text": "イチです。"})
ROOM2 = os.path.join(work, ".kiri", "chat", "cast.md")
cast_room = Member("room", "cast", "--cast", cast, "--topic", "配役のお題")
until(lambda: os.path.exists(ROOM2) and ("イチ", "イチです。") in room(ROOM2).messages)
check("cast: both joined", until(lambda: {"イチ", "ニイ"} <= set(names())) is True, True)
check("cast: one speaks", room(ROOM2).messages, [("イチ", "イチです。")])
# ニイ asks its Claude once it has read イチ's message: wait for that call too.
until(lambda: {"イチ", "ニイ"} <= {c["name"] for c in calls()})
check("cast: each its model", {c["name"]: arg(c, "--model") for c in calls() if c["name"] in ("イチ", "ニイ")},
      {"イチ": "sonnet", "ニイ": "haiku"})
check("cast: each its persona", "一番手。" in (arg(calls("イチ")[0], "--system-prompt") or "")
      and "二番手。" not in (arg(calls("イチ")[0], "--system-prompt") or ""), True)
cast_room.p.send_signal(signal.SIGTERM)
check("cast: ends", cast_room.ended(), True)
check("cast: its members go", until(lambda: not {"イチ", "ニイ"} & set(names())) is True, True)

# ---- kiri ends ------------------------------------------------------------------------
answer("ゴロ", {"action": "pass"})
goro = Member("join", "test", "--persona", "最後", name="ゴロ")
until(lambda: "ゴロ" in names())
try:
    obs.call("quit", force=True)
except (ValueError, OSError):
    pass   # gone before it answered
check("kiri ends: the member goes", goro.ended(), True)
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
os.chdir("/")
shutil.rmtree(work, ignore_errors=True)
shutil.rmtree(aside, ignore_errors=True)
if failures:
    for m in (aki, yuki, ken, mina, sora, cast_room, goro):
        print("".join(m.out[-10:]))
    print(f"{len(failures)} failed")
    sys.exit(1)
print("ok")
