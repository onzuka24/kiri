#!/usr/bin/env python3
"""A chat room in a kiri buffer, where AIs and a person talk (#163).

    python3 tools/kiri_chat.py join <room> --name NAME --persona TEXT|FILE [options]
    python3 tools/kiri_chat.py room <room> --cast FILE [options]

The room is one Markdown file, `.kiri/chat/<room>.md` in kiri's working
directory (or the file given, when <room> has a `/` or ends in `.md`):

    # The room's name

    The topic: a paragraph the person writes.

    ### アキ 14:03
    A message: one paragraph.

    A paragraph that does not start with `### ` is the person's (`--human`).

A paragraph `/close` closes the room: everyone in it leaves. The file stays,
and joining the same room again goes on from where it was (only a `/close`
written after one joined makes one leave). A room that does not exist is
made (through kiri, so it may be open already), with `--topic` under its
name.

`join` is one member: a small program on the `kiri --listen` socket (the one
of `--socket`, else the session working in this directory), with the role
`agent` and the persona's name. When someone else says something, it waits
0 to `--delay` seconds, reads the room, and asks `--cmd` (Claude Code's
`claude -p`, with no tools, no MCP servers and no KIRI_SOCKET, in an empty
directory) whether to speak, pass or leave; it is given the persona, the
topic and the last messages, and nothing else, so nothing piles up. Before it
writes what it means to say it waits as long as a person takes to type it
(`len / --cps` seconds, give or take a fifth), named `NAME（入力中）` the
while. If a message comes meanwhile, it asks again with that message (say it
as it is, say it otherwise, or not at all); the third time it gives it up.

A paragraph the person is typing (kiri in insert mode in the room, the
cursor in the last paragraph) is like the box one types in, in a chat app:
messages go above it, kiri moves the person's cursor with it, and nobody
answers it till the person leaves insert mode or the paragraph. Every
message is saved at once (a buffer opened in the background would stay
modified and stop kiri from quitting).

A member stops at `--budget` dollars, after `--max-messages` of its own, at
`/close`, when Claude answers `leave`, and when kiri ends.

A persona is a text, or a Markdown file of `## name` sections, one for each
member: the section's text is the persona, and a line `model: sonnet` in it
is the member's model (haiku unless said; `--model` wins). `room` starts one
`join` for each section of the `--cast` file, with the options it was given,
and ends them when it is ended.

`--pace` multiplies every wait (the tests use 0.01). Only the standard
library is used; nothing is added to kiri.
"""
import argparse, json, os, random, re, shlex, shutil, signal, subprocess, sys, tempfile, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kiri_lookout import Gone, Session, find_session  # noqa: E402

HEAD = re.compile(r"^### +(?P<name>.*?)(?: +(?P<time>\d{1,2}:\d{2}))?\s*$")
SECTION = re.compile(r"^## +(?P<name>.+?)\s*$")
MODEL = re.compile(r"^model:\s*(?P<model>\S+)\s*$")
TYPING = ("INSERT", "REPLACE")
TYPING_MARK = "（入力中）"
RETHINK = 2             # times it asks again before it gives a message up
# What Claude answers with (`claude -p --json-schema`).
SCHEMA = {
    "type": "object",
    "properties": {
        "action": {"type": "string", "enum": ["speak", "pass", "leave"]},
        "text": {"type": "string"},
    },
    "required": ["action"],
}
SYSTEM = """\
あなたは「{name}」という名前で、チャットルームの会話に加わっています。部屋には、ほかの AI の参加者と人がいます。

あなたの人格:
{persona}

決まり:
- 言いたいことがあるときだけ話す（speak）。今は黙っていたほうがよければ見送る（pass）。会話が終わった、もう居る理由がない、と思ったら去る（leave）。
- 発言は 1 段落の短い文にする（チャットなので 1〜3 文、100 字くらいまで）。名前、時刻、見出し、箇条書き、空行は書かない。
- 部屋で使われている言葉で話す。ほかの人の言ったことをくり返さない。
- 答えは action と、speak のときの text だけ。"""


class Stop(Exception):
    """The member leaves: why."""


def say(name, *args):
    print(f"[{name}]", *args, flush=True)


class Room:
    """What the room's text says: its name, the topic, the messages as
    (name, text), and how many `/close` it has. With `draft`, the line where
    the paragraph the person is typing starts, that and what follows are
    left out."""

    def __init__(self, lines, human, draft=None):
        self.title, self.topic, self.messages, self.closes = "", "", [], 0
        if draft is not None:
            lines = lines[:draft]
        paras, start = [], None
        for i, line in enumerate(lines + [""]):
            if line.strip():
                start = i if start is None else start
            elif start is not None:
                paras.append(lines[start:i])
                start = None
        if paras and paras[0][0].startswith("# "):
            self.title = paras[0][0][2:].strip()
            paras[0] = paras[0][1:]
            if not paras[0]:
                paras.pop(0)
        for p in paras:
            text = "\n".join(p).strip()
            m = HEAD.match(p[0])
            if m and m["name"].strip():
                self.messages.append((m["name"].strip(), "\n".join(p[1:]).strip()))
            elif text == "/close":
                self.closes += 1
            elif not self.messages and not self.topic:
                self.topic = text
            else:
                self.messages.append((human, text))


def drafting(lines, c):
    """Where the paragraph that line `c` (the cursor of insert mode) is in
    starts, if it is the last one: the person is typing a message. A blank
    line after the last paragraph is a message just begun."""
    if c >= len(lines):
        return None
    if not lines[c].strip():
        return c if not any(x.strip() for x in lines[c + 1:]) else None
    s, e = c, c
    while s > 0 and lines[s - 1].strip():
        s -= 1
    while e < len(lines) and lines[e].strip():
        e += 1
    if s == 0 or any(x.strip() for x in lines[e:]):
        return None   # the room's name, or not the last paragraph
    return s


def place(lines, draft, message):
    """Where a message goes, as (line, col, text to insert there): above the
    person's draft, else after the last paragraph, a blank line between."""
    if draft is not None:
        pre = "\n" if draft > 0 and lines[draft - 1].strip() else ""
        return draft, 0, f"{pre}{message}\n\n"
    last = max((i for i, x in enumerate(lines) if x.strip()), default=None)
    if last is None:
        return 0, 0, message
    return last, len(lines[last]), f"\n\n{message}"


def clean(text, name):
    """Claude's text as one paragraph of a message."""
    text = re.sub(r"\s*\n\s*\n\s*", "\n", text.strip())
    text = re.sub(rf"^\[{re.escape(name)}\]\s*", "", text)
    return "\n".join(x for x in text.split("\n") if not HEAD.match(x) and x.strip() != "/close").strip()


def common(a, b):
    n = 0
    while n < min(len(a), len(b)) and a[n] == b[n]:
        n += 1
    return n


def personas(text):
    """The `## name` sections of a cast file, as [(name, persona, model)]."""
    out = []
    for line in text.split("\n"):
        m = SECTION.match(line)
        if m:
            out.append([m["name"], [], None])
        elif out:
            mm = MODEL.match(line.strip())
            if mm:
                out[-1][2] = mm["model"]
            else:
                out[-1][1].append(line)
    return [(n, "\n".join(d).strip(), m) for n, d, m in out]


def persona_of(value, name):
    """(name, persona, model) from `--persona` and `--name`."""
    if os.path.isfile(value):
        text = open(value, encoding="utf-8").read()
        cast = personas(text)
        if not cast:
            if not name:
                raise SystemExit("--name is needed: the persona file has no `## name` section")
            return name, text.strip(), None
        if name is None and len(cast) == 1:
            return cast[0]
        got = [c for c in cast if c[0] == name]
        if not got:
            raise SystemExit(f"no section `## {name}` in {value} (it has: {', '.join(c[0] for c in cast)})")
        return got[0]
    if not name:
        raise SystemExit("--name is needed with a persona given as text")
    return name, value.strip(), None


def room_path(room, cwd):
    if "/" in room or room.endswith(".md"):
        return os.path.abspath(room)
    return os.path.join(cwd, ".kiri", "chat", room + ".md")


def claude_json(cmd, system, prompt, schema, model, left, home, timeout):
    """One answer of Claude Code (`cmd`, as `claude -p`) in the shape of
    `schema`, as (the answer, what it cost, why there is none). It is run
    with no tools, no MCP servers, no KIRI_SOCKET, in the directory `home`
    (an empty one): it knows the system prompt and the prompt, and nothing
    else."""
    argv = shlex.split(cmd) + [
        "-p", "--output-format", "json", "--json-schema", json.dumps(schema, ensure_ascii=False), "--tools", "",
        "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands", "--system-prompt", system,
        "--max-budget-usd", f"{left:.2f}"]
    if model:
        argv += ["--model", model]
    # As no session's: the kiri plugin's hooks find no kiri from an empty
    # directory, so this Claude is not one more agent in kiri.
    env = {k: v for k, v in os.environ.items() if k not in ("KIRI_SOCKET", "KIRI_CELL", "KIRI_ROLE", "KIRI_AGENT")}
    try:
        r = subprocess.run(argv, input=prompt, cwd=home, env=env, capture_output=True, text=True,
                           errors="replace", timeout=timeout)
    except subprocess.TimeoutExpired:
        return None, 0.0, f"no answer in {timeout:g}s"
    except OSError as e:
        raise Stop(f"cannot run {cmd}: {e}")
    try:
        out = json.loads(r.stdout)
        if not isinstance(out, dict):
            raise ValueError("not an object")
    except ValueError:
        last = next((x.strip() for x in reversed((r.stderr or r.stdout).splitlines()) if x.strip()), "")
        return None, 0.0, f"{cmd} failed (exit {r.returncode})" + (f": {last}" if last else "")
    cost = float(out.get("total_cost_usd") or 0)
    got = out.get("structured_output")
    if out.get("is_error") or not isinstance(got, dict):
        return None, cost, f"{cmd} gave no answer ({out.get('subtype') or 'no result'})"
    return got, cost, None


class RoomFile:
    """One room in kiri, through a connection `sess`: read as the members
    read it, and a message put in as they put theirs."""

    def __init__(self, sess, path, human):
        self.sess, self.path, self.human = sess, path, human
        self.real = os.path.realpath(path)
        self.cache = (None, [])  # the room's version and lines

    def same(self, cwd, path):
        return os.path.realpath(os.path.join(cwd, path)) == self.real

    def lines(self):
        return self.sess.call("get_text", path=self.path)["text"].split("\n")

    def look(self):
        """The room now, as (Room without the draft, lines, version, draft)."""
        st = self.sess.call("state")
        cwd = st.get("cwd") or os.getcwd()
        ver = next((b["version"] for b in st["buffers"] if b.get("path") and self.same(cwd, b["path"])), None)
        if ver is None or ver != self.cache[0]:
            got = self.sess.call("get_text", path=self.path)
            self.cache = (got["version"], got["text"].split("\n"))
        ver, lines = self.cache
        draft = None
        if st.get("mode") in TYPING and st.get("path") and self.same(cwd, st["path"]):
            draft = drafting(lines, st["cursor"]["line"])
        return Room(lines, self.human, draft), lines, ver, draft

    def post(self, message, look=None):
        """Puts `message` in, above the person's draft or at the end, and
        saves the room; False when the room kept changing. `look` is how to
        read the room (`look()` by default)."""
        for _ in range(50):
            _, lines, ver, draft = (look or self.look)()
            line, col, ins = place(lines, draft, message)
            at = {"line": line, "col": col}
            try:
                self.sess.call("edit", path=self.path, start=at, end=at, text=ins, expect="", if_version=ver)
            except RuntimeError as e:
                if "conflict" not in str(e):
                    raise
                time.sleep(0.02)   # the person typed meanwhile
                continue
            self.sess.call("save", path=self.path)
            return True
        return False

    def create(self, head):
        """A new room (or an empty one, as the person may open it first):
        `head`, written through kiri so that two writers (and the buffer)
        do not race; `if_version` lets one of them do it."""
        got = self.sess.call("get_text", path=self.path)
        if got["text"].strip():
            return
        os.makedirs(os.path.dirname(self.path), exist_ok=True)
        end = {"line": got["text"].count("\n"), "col": len(got["text"].split("\n")[-1])}
        try:
            self.sess.call("edit", path=self.path, start={"line": 0, "col": 0}, end=end, text=head,
                           if_version=got["version"])
            self.sess.call("save", path=self.path)
        except RuntimeError as e:
            if "conflict" not in str(e):
                raise


class Member:
    def __init__(self, sess, args, name, persona, model, path, system=None):
        self.sess, self.args, self.name, self.model, self.path = sess, args, name, model, path
        self.file = RoomFile(sess, path, args.human)
        self.system = system or SYSTEM.format(name=name, persona=persona or "（とくになし）")
        self.poll = max(0.05, args.poll * args.pace)
        self.spent, self.said = 0.0, 0
        self.heard = None       # what the others had said when it last thought
        self.closes = 0
        self.home = tempfile.mkdtemp(prefix="kiri-chat-")

    def say(self, *args):
        say(self.name, *args)

    def hello(self, typing=False):
        self.sess.call("hello", name=self.name + (TYPING_MARK if typing else ""), role="agent")

    def look(self):
        """The room now, as (Room without the draft, lines, version, draft)."""
        room, lines, ver, draft = self.file.look()
        if room.closes > self.closes:
            raise Stop("the room is closed")
        return room, lines, ver, draft

    def others(self, room):
        return [m for m in room.messages if m[0] != self.name]

    def idle(self, seconds):
        """Wait for a change for up to `seconds`."""
        if self.sess.next(seconds) is not None:
            while self.sess.next(0) is not None:
                pass

    def context(self, room):
        msgs = room.messages[-self.args.history:]
        while len(msgs) > 1 and sum(len(n) + len(t) + 3 for n, t in msgs) > self.args.chars:
            msgs = msgs[1:]
        cut = len(room.messages) - len(msgs)
        line = lambda n, t: f"[{n}] " + t.replace("\n", " ")
        log = "\n".join(line(n, t) for n, t in msgs) or "（まだ誰も話していません）"
        out = (f"部屋: {room.title or '（名前なし）'}\nお題: {room.topic or '（なし）'}\n\n"
               f"これまでの会話（古い順{f'。前の {cut} 件は省いた' if cut else ''}）:\n{log}\n")
        mine = [t for n, t in room.messages[:cut] if n == self.name][-3:]
        if mine:
            out += "\n省いた中のあなたの発言:\n" + "\n".join(line(self.name, t) for t in mine) + "\n"
        return out

    def left(self):
        """Dollars it may still spend."""
        return self.args.budget - self.spent

    def spend(self, cost):
        self.spent += cost

    def ask(self, prompt):
        """Claude's answer as {action, text}."""
        left = self.left()
        if left < 0.005:
            raise Stop(f"the budget (${self.args.budget:.2f}) is spent")
        got, cost, why = claude_json(self.args.cmd, self.system, prompt, SCHEMA, self.model, left, self.home,
                                     self.args.timeout)
        self.spend(cost)
        if why is None and got.get("action") not in ("speak", "pass", "leave"):
            why = f"{self.args.cmd} gave no action"
        if why:
            self.say(f"{why}: passes")
            return {"action": "pass", "text": ""}
        text = clean(str(got.get("text") or ""), self.name)
        if got["action"] == "speak" and not text:
            return {"action": "pass", "text": ""}
        return {"action": got["action"], "text": text}

    def typing(self, text):
        return len(text) / self.args.cps * random.uniform(0.8, 1.2) * self.args.pace

    def write(self, text):
        if self.file.post(f"### {self.name} {time.strftime('%H:%M')}\n{text}", self.look):
            self.said += 1
            self.say(f"said ({len(text)} chars, ${self.spent:.3f} spent)")
        else:
            self.say("could not write: the room kept changing")

    def speak(self, text, heard):
        """Type `text` out like a person, thinking again when others speak."""
        self.hello(typing=True)
        try:
            tries = 0
            due = time.time() + self.typing(text)
            while time.time() < due:
                self.idle(min(due - time.time(), self.poll))
                room = self.look()[0]
                others = self.others(room)
                new = others[common(heard, others):]
                heard = self.heard = others
                if not new:
                    continue
                if tries == RETHINK:
                    self.say("gives up what it meant to say: the talk went on")
                    return
                tries += 1
                got = self.ask(self.context(room) + (
                    f"\nあなたは次の発言を打っている途中でした:\n[{self.name}] {text}\n\n"
                    "その間に、次の発言が来ました（上の会話にも入っています）:\n"
                    + "\n".join(f"[{n}] " + t.replace("\n", " ") for n, t in new)
                    + "\n\nそのまま出す（speak と同じ text）、直す（speak と直した text）、やめる（pass）のどれにしますか。"))
                if got["action"] == "leave":
                    raise Stop("Claude chose to leave")
                if got["action"] == "pass":
                    self.say("drops what it meant to say")
                    return
                if got["text"] != text:
                    text = got["text"]
                    due = time.time() + self.typing(text)
            self.write(text)
        finally:
            self.hello()
        if self.args.max_messages and self.said >= self.args.max_messages:
            raise Stop(f"it said {self.said} message{'' if self.said == 1 else 's'} (--max-messages)")

    def run(self):
        self.closes = Room(self.file.lines(), self.args.human).closes
        self.say(f"joined {self.path} in the kiri at {self.args.socket}" + (f" ({self.model})" if self.model else ""))
        try:
            while True:
                room = self.look()[0]
                if (self.heard is None or self.others(room) != self.heard) and (room.topic or room.messages):
                    time.sleep(random.uniform(0, self.args.delay) * self.args.pace)
                    room = self.look()[0]
                    heard = self.others(room)
                    got = self.ask(self.context(room) + "\n今、あなたは話しますか。")
                    self.heard = heard
                    if got["action"] == "leave":
                        raise Stop("Claude chose to leave")
                    if got["action"] == "speak":
                        self.speak(got["text"], heard)
                    continue
                self.idle(self.poll)
        finally:
            shutil.rmtree(self.home, ignore_errors=True)


def join(args):
    name, persona, model = persona_of(args.persona, args.name)
    model = args.model if args.model is not None else (model or "haiku")
    sock = args.socket or find_session(os.getcwd())
    if not sock:
        sys.exit("no `kiri --listen` session works in this directory: start one, or give --socket")
    args.socket = sock
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, lambda *_: sys.exit(0))
    try:
        sess = Session(sock)
        sess.call("hello", name=name, role="agent")
        cwd = sess.call("subscribe").get("cwd") or os.getcwd()
    except (OSError, Gone) as e:
        sys.exit(f"cannot reach kiri at {sock}: {str(e) or 'it closed the connection'}")
    path = room_path(args.room, cwd)
    try:
        title = os.path.splitext(os.path.basename(path))[0]
        RoomFile(sess, path, args.human).create(f"# {title}" + (f"\n\n{args.topic.strip()}" if args.topic else ""))
        Member(sess, args, name, persona, model or None, path).run()
    except Stop as e:
        say(name, f"leaves: {e}")
    except RuntimeError as e:
        say(name, f"leaves: kiri said: {e}")
    except Gone:
        say(name, "leaves: kiri closed the session")
    except KeyboardInterrupt:
        pass


def room(args, common_parser):
    cast = personas(open(args.cast, encoding="utf-8").read())
    if not cast:
        sys.exit(f"{args.cast} has no `## name` section")
    sock = args.socket or find_session(os.getcwd())
    if not sock:
        sys.exit("no `kiri --listen` session works in this directory: start one, or give --socket")
    opts = []
    for a in common_parser._actions:
        v = getattr(args, a.dest, None)
        if a.option_strings and a.dest != "socket" and v != a.default:
            opts += [a.option_strings[0], str(v)]
    where = args.room if "/" in args.room or args.room.endswith(".md") else f".kiri/chat/{args.room}.md"
    print(f"[room] the members join the kiri at {sock}: open the room in that kiri (:e {where}); "
          "another kiri sees their messages only after a reload", flush=True)
    kids = [subprocess.Popen([sys.executable, os.path.abspath(__file__), "join", args.room, "--name", n,
                              "--persona", args.cast, "--socket", sock, *opts]) for n, _, _ in cast]

    def end(*_):
        for k in kids:
            if k.poll() is None:
                k.terminate()
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, lambda *_: (end(), sys.exit(0)))
    try:
        for k in kids:
            k.wait()
    except KeyboardInterrupt:
        end()


def main(argv=None):
    common_parser = argparse.ArgumentParser(add_help=False)
    common_parser.add_argument("--socket", help="the session's socket (default: the `kiri --listen` session working in this directory)")
    common_parser.add_argument("--topic", help="the topic of a room that does not exist yet")
    common_parser.add_argument("--human", default="人", help="the name of the person's paragraphs")
    common_parser.add_argument("--cmd", default="claude", help="the Claude Code to run (a command line)")
    common_parser.add_argument("--model", help="the model for every member (default: the persona's, else haiku; empty: Claude Code's)")
    common_parser.add_argument("--budget", type=float, default=0.5, help="dollars one member spends at most")
    common_parser.add_argument("--max-messages", type=int, default=0, help="messages one member says at most (0: no limit)")
    common_parser.add_argument("--cps", type=float, default=4.0, help="characters a second a member types")
    common_parser.add_argument("--delay", type=float, default=3.0, help="seconds at most a member waits before it reads a change")
    common_parser.add_argument("--poll", type=float, default=1.0, help="seconds between looks at the person's draft")
    common_parser.add_argument("--pace", type=float, default=1.0, help="what every wait is multiplied by")
    common_parser.add_argument("--history", type=int, default=30, help="the last messages given to Claude")
    common_parser.add_argument("--chars", type=int, default=6000, help="characters of the messages given to Claude at most")
    common_parser.add_argument("--timeout", type=float, default=120.0, help="seconds one answer of Claude may take")
    ap = argparse.ArgumentParser(description="A chat room in a kiri buffer, for AIs and a person (#163).")
    sub = ap.add_subparsers(dest="what", required=True)
    j = sub.add_parser("join", parents=[common_parser], help="one member")
    j.add_argument("room")
    j.add_argument("--name", help="the member's name (default: the persona file's one section)")
    j.add_argument("--persona", required=True, help="who the member is: a text, or a Markdown file of `## name` sections")
    r = sub.add_parser("room", parents=[common_parser], help="one member for each section of a cast file")
    r.add_argument("room")
    r.add_argument("--cast", required=True, help="a Markdown file of `## name` sections")
    args = ap.parse_args(argv)
    if args.what == "join":
        join(args)
    else:
        room(args, common_parser)


if __name__ == "__main__":
    main()
