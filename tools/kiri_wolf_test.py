"""Tests for tools/kiri_wolf.py, werewolf in the chat rooms (#164).

usage: python3 tools/kiri_wolf_test.py target/release/kiri
Starts kiri with a screen (a PTY) and `--listen` in a temporary directory,
and a game of five: four players of a cast file, whose `claude` is a
stand-in (it notes how it was run and what it was given, and answers what
the test put in its queue: the night's choice, the talk, the vote), and a
person (the seer), whose night's action and vote the test writes into the
rooms as a person would.

The game is fixed: アキ is the werewolf and kills ミナ, the person sees
アキ, ケン and ソラ talk, everyone but アキ votes for アキ, the village
wins. It checks the rooms (day, werewolves, the GM's record, the person's
own), game.json, that the talk ends at --talk, and that the secrets are
kept: no villager was given the werewolves' room, the GM's record, the
roles of the others or the seer's answers; the werewolf was given its
room. Then a game with no budget stops at once.

Exits 1 if a check fails. Some 10 seconds.
"""
import json, os, pty, re, select, shlex, shutil, socket, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
TOOLS = os.path.dirname(os.path.abspath(__file__))
WOLF = os.path.join(TOOLS, "kiri_wolf.py")
sys.path.insert(0, TOOLS)
from kiri_chat import Room, RoomFile  # noqa: E402
from kiri_wolf import deal  # noqa: E402

failures = []


def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")


def until(pred, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        got = pred()
        if got:
            return got
        time.sleep(0.05)
    return pred()


class Conn:
    """A plain RPC client on the session's socket (what RoomFile needs of one)."""
    def __init__(self, name, role="viewer"):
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


# ---- the roles are dealt as asked ------------------------------------------------
import random  # noqa: E402
names = ["a", "b", "c", "d", "e", "f", "g"]
roles = deal(names, {"a": "seer"}, 2, random.Random(3))
check("deal: two werewolves, one seer", sorted(roles.values()).count("wolf"), 2)
check("deal: the seer fixed", (roles["a"], list(roles.values()).count("seer")), ("seer", 1))

work = os.path.realpath(tempfile.mkdtemp(prefix="kwolf-"))
aside = os.path.realpath(tempfile.mkdtemp(prefix="kwolf-claude-"))
os.chdir(work)
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
os.environ.pop("KIRI_SOCKET", None)   # given by a kiri this runs under (#108): not ours
FAKE = os.path.join(aside, "claude")
open(FAKE, "w").write(f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
prompt = sys.stdin.read()
system = args[args.index("--system-prompt") + 1]
schema = json.loads(args[args.index("--json-schema") + 1])
props = schema["properties"]
name = system.split("「", 1)[1].split("」", 1)[0]
kind = "talk" if "action" in props else "vote" if "reason" in props else "kill" if "text" in props else "see"
with open({os.path.join(aside, "calls")!r}, "a") as f:
    f.write(json.dumps({{"name": name, "kind": kind, "system": system, "prompt": prompt, "args": args,
                        "socket": "KIRI_SOCKET" in os.environ, "cwd": os.getcwd()}}, ensure_ascii=False) + "\\n")
q = os.path.join({aside!r}, name + "." + kind + ".jsonl")
answers = [json.loads(x) for x in open(q)] if os.path.exists(q) else []
typing = "あなたは次の発言を打っている途中でした:\\n[" + name + "] "
if kind == "talk" and typing in prompt:   # thinking again: say it as it was
    a = {{"action": "speak", "text": prompt.split(typing, 1)[1].split("\\n", 1)[0]}}
elif answers:
    a = answers.pop(0)
elif kind == "talk":
    a = {{"action": "pass"}}
else:
    a = {{"target": props["target"]["enum"][0]}}
open(q, "w").write("".join(json.dumps(x, ensure_ascii=False) + "\\n" for x in answers))
cost = a.pop("cost", 0.001)
print(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "total_cost_usd": cost,
                  "structured_output": a}}, ensure_ascii=False))
""")
os.chmod(FAKE, 0o755)


def answer(name, kind, *answers):
    with open(os.path.join(aside, f"{name}.{kind}.jsonl"), "a") as f:
        for a in answers:
            f.write(json.dumps(a, ensure_ascii=False) + "\n")


def calls():
    path = os.path.join(aside, "calls")
    return [json.loads(x) for x in open(path, encoding="utf-8")] if os.path.exists(path) else []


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
obs = Conn("observer")
GAME = os.path.join(work, ".kiri", "chat", "g1")


def text(name, game=GAME):
    return obs.call("get_text", path=os.path.join(game, name))["text"]


def room(name, human="ヒト"):
    return Room(text(name).split("\n"), human)


def names():
    return {a["name"] for a in obs.call("agents")["agents"] if a.get("role") == "agent" and a.get("name")}


def start(game, *more):
    p = subprocess.Popen([sys.executable, WOLF, game, "--cast", cast, "--socket", "k.sock", "--pace", "0.01",
                          "--cmd", f"{shlex.quote(sys.executable)} {shlex.quote(FAKE)}", "--seed", "1", *more],
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    out = []
    threading.Thread(target=lambda: [out.append(x) for x in p.stdout], daemon=True).start()
    return p, out


cast = os.path.join(aside, "cast.md")
open(cast, "w").write("# 配役\n\n## アキ\n明るい。\n\n## ケン\n疑い深い。\n\n## ソラ\n詩人。\n\n## ミナ\n静か。\n")
answer("アキ", "kill", {"target": "ミナ", "text": "ヒミツの作戦: 今夜はミナ。"})
answer("ケン", "talk", {"action": "speak", "text": "誰が怪しいと思う？"})
answer("ソラ", "talk", {"action": "speak", "text": "アキの言葉が霧のようだ。"})
answer("ケン", "vote", {"target": "アキ", "reason": "怪しい"})
answer("ソラ", "vote", {"target": "アキ", "reason": "霧"})
answer("アキ", "vote", {"target": "ケン", "reason": "疑い深いから"})
gm, out = start("g1", "--human", "ヒト", "--roles", "アキ=wolf,ヒト=seer", "--talk", "2",
                "--day-seconds", "30", "--human-timeout", "30")

# ---- the person: the night's action in their own room ------------------------------------
you = RoomFile(obs, os.path.join(GAME, "ヒト.md"), "ヒト")
until(lambda: os.path.exists(os.path.join(GAME, "ヒト.md")) and "/see" in text("ヒト.md"))
check("the players are in kiri, and the GM", {"GM", "アキ", "ケン", "ソラ", "ミナ"} <= until(lambda: names()), True)
check("the person is told their role", "あなたは占い師です" in text("ヒト.md"), True)
you.post("/see アキ")
check("the person is given the seer's answer", until(lambda: "アキ は人狼です" in text("ヒト.md")) is True, True)

# ---- the day: the talk, then the person votes in the day room ----------------------------
check("the vote is called", until(lambda: "投票してください" in text("day.md"), 30) is True, True)
day = RoomFile(obs, os.path.join(GAME, "day.md"), "ヒト")
day.post("/vote アキ")
check("the game ends", until(lambda: gm.poll() is not None, 30) is not False and gm.poll() == 0, True)
r = room("day.md")
said = [m for m in r.messages]
gm_said = [t for n, t in said if n == "GM"]
check("the morning's victim", any("ミナ が無残な姿で見つかりました" in t for t in gm_said), True)
i_morning = next(i for i, (n, t) in enumerate(said) if n == "GM" and "朝です" in t)
i_vote = next(i for i, (n, t) in enumerate(said) if n == "GM" and "投票してください" in t)
check("the talk ends at --talk", sorted(n for n, _ in said[i_morning + 1:i_vote]), ["ケン", "ソラ"])   # either first
check("the vote", any("ケン→アキ" in t and "アキ→ケン" in t and "ヒト→アキ" in t and "最も多いのは アキ（3 票）" in t
                      and "アキ が処刑されました" in t for t in gm_said), True)
end = gm_said[-1]
check("the end: the village wins", "村人の側の勝ちです" in end, True)
check("the end: the roles told", "アキ: 人狼" in end and "ヒト: 占い師" in end and "ケン: 村人" in end, True)
check("no roles in the day room before the end", any("アキ: 人狼" in t or "アキ=人狼" in t for t in gm_said[:-1]), False)
check("the werewolves' room", "ヒミツの作戦: 今夜はミナ。" in text("wolves.md"), True)
log = text("gm.md")
check("the GM's record: the roles", "アキ=人狼" in log and "ヒト=占い師（人）" in log, True)
check("the GM's record: the night", "アキ が ミナ を選んだ" in log and "占い師 ヒト が アキ を占った: 人狼" in log, True)
check("the GM's record: the vote's reasons", "アキ→ケン（疑い深いから）" in log, True)
state = json.load(open(os.path.join(GAME, "game.json")))
check("game.json", (state["phase"], state["winner"], state["day"]), ("end", "village", 1))
check("game.json: the players", {p["name"]: (p["role"], p["alive"]) for p in state["players"]},
      {"アキ": ("wolf", False), "ケン": ("villager", True), "ソラ": ("villager", True), "ミナ": ("villager", False),
       "ヒト": ("seer", True)})
check("the players leave kiri", until(lambda: not ({"アキ", "ケン", "ソラ", "ミナ"} & names())) is True, True)
check("saved", "ゲームが終わりました" in open(os.path.join(GAME, "day.md"), encoding="utf-8").read(), True)

# ---- the secrets ----------------------------------------------------------------
seen = calls()
village = [c for c in seen if c["name"] in ("ケン", "ソラ", "ミナ")]
check("villagers were asked", len(village) >= 4, True)
for c in village:
    given = c["system"] + c["prompt"]
    for secret in ("ヒミツ", "人狼の部屋の会話", "アキ=人狼", "仲間の人狼", "見物する人のための記録", "は人狼です", "占いの結果"):
        if secret in given:
            check(f"{c['name']} ({c['kind']}) was not given {secret}", "given", "not given")
    check(f"{c['name']} knows its role", "あなたは村人です" in c["system"], True)
wolf = [c for c in seen if c["name"] == "アキ"]
check("the werewolf was given its room (in the day)", any("ヒミツの作戦" in c["prompt"] for c in wolf if c["kind"] != "kill"), True)
check("the werewolf knows its role", all("あなたは人狼です" in c["system"] for c in wolf), True)
check("no KIRI_SOCKET, no tools", {(c["socket"], c["args"][c["args"].index("--tools") + 1]) for c in seen}, {(False, "")})
check("the cast's model", {c["args"][c["args"].index("--model") + 1] for c in seen}, {"haiku"})
check("not in kiri's directory", any(c["cwd"].startswith(work) for c in seen), False)

# ---- no budget: it stops at once ------------------------------------------------------------
gm2, out2 = start("g2", "--budget", "0", "--quiet")
check("no budget: ends", until(lambda: gm2.poll() is not None, 15) is not False and gm2.poll() == 0, True)
check("no budget: says so", "ゲームはここで止まります" in text("day.md", os.path.join(work, ".kiri", "chat", "g2")), True)

try:
    obs.call("quit", force=True)
except (ValueError, OSError, RuntimeError):
    pass
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
os.chdir("/")
shutil.rmtree(work, ignore_errors=True)
shutil.rmtree(aside, ignore_errors=True)
if failures:
    print("".join(out[-40:]))
    print(f"{len(failures)} failed")
    sys.exit(1)
print("ok")
