#!/usr/bin/env python3
"""Werewolf in kiri's chat rooms (#164).

    python3 tools/kiri_wolf.py <game> --cast FILE [--human NAME] [options]

A game is a directory of rooms, `.kiri/chat/<game>/` in kiri's working
directory (the session of `--socket`, else the one working here):

- `day.md`, the day room: everyone talks there, and the game master (GM)
  says what happens (the night's victim, the votes, who is executed)
- `wolves.md`, the werewolves' room: they talk there at night
- `gm.md`, the GM's record, for those watching: the roles and every
  night's actions, from the start
- `<name>.md`, the person's own room when a person plays (`--human`): the
  GM tells them their role there, asks for their night's action
  (`/kill name`, `/see name`) and gives the seer's answers
- `game.json`, where the game is (phase, day, who is alive with what
  role), for the hub's page of the game (`/game`). `day` counts the
  nights: night N is followed by the morning, the talk and the vote of
  day N + 1

The GM is this program, not a model: it hands out the roles (`--roles`
fixes some, the rest at random by `--seed`; `--wolves` werewolves, one
seer, the others villagers), and goes night (the werewolves choose whom
to kill, the seer whom to see) → morning (the victim) → the day's talk →
the vote (most votes is executed, a tie is drawn) → … till the
werewolves are all gone (the village wins) or as many as the others.

The players of the cast file (`## name` sections, as tools/kiri_chat.py
reads them; `model:` lines too) are Claude Code (`claude -p`, haiku
unless said), asked by this program: in the day's talk as the members of
kiri_chat.py (they speak when they want, with a person's pace), and for
the night's action and the vote with an answer of a fixed shape. The
secrets are kept by the program: a player is given its own role, the day
room, and what it may know (a werewolf its mates and the werewolves'
room, the seer its own answers), and nothing else; Claude gets no tools.

The day's talk ends after `--talk` messages (default: twice the living),
or `--day-seconds`; a player says at most its share of them and one more
(then it listens, and costs nothing). A person who plays (`--human`) talks in the day room
in kiri as anyone, votes there with a paragraph `/vote name`, and does
their night's action in their own room; they have `--human-timeout`
seconds (else the GM draws for them). The game stops when it has spent
`--budget` dollars.

Only the standard library is used; nothing is added to kiri.
"""
import argparse, collections, json, os, random, re, shutil, signal, socket, sys, tempfile, threading, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kiri_chat import Gone, Member, Room, RoomFile, Session, Stop, claude_json, find_session, personas, say  # noqa: E402

GM = "GM"
ROLES = {"wolf": "人狼", "seer": "占い師", "villager": "村人"}
ROLE_TEXT = {
    "wolf": "あなたは人狼です。夜に村人の側の人を 1 人ずつ襲います。昼は村人のふりをして、疑いをほかへ向けてください。"
            "人狼の数が村人の側の数と同じになれば、人狼の勝ちです。",
    "seer": "あなたは占い師です（村人の側）。夜に 1 人を占い、人狼かどうかを知ります。人狼を全員処刑すれば、村人の側の勝ちです。",
    "villager": "あなたは村人です。話し合いで人狼を見つけて処刑すれば、村人の側の勝ちです。",
}
SYSTEM = """\
あなたは「{name}」という名前で、人狼ゲームに加わっています。ほかのプレイヤーは AI と人です。

あなたの人格:
{persona}

{role}

決まり:
- 昼の部屋の話し合いに加わる。言いたいことがあるときだけ話す（speak）。今は黙っていたほうがよければ見送る（pass）。
- 発言は 1 段落の短い文にする（1〜3 文、100 字くらいまで）。名前、時刻、見出し、箇条書き、空行は書かない。
- 自分の役職について嘘をついてもよい。ただし、知らないはずのことを知っている素振りは見せない。
- 部屋で使われている言葉で話す。"""


class Over(Exception):
    """The game stops before its end: why."""


class Player:
    def __init__(self, name, persona, model, human=False):
        self.name, self.persona, self.model, self.human = name, persona, model, human
        self.role, self.alive, self.how = "villager", True, None
        self.notes = []          # the seer's answers
        self.sess = None         # its own connection to kiri
        self.rooms = {}          # the rooms it may read, through that connection
        self.system = ""


def log_of(room, history, chars, skip=()):
    """The last messages of a room, as lines `[name] text`."""
    msgs = [m for m in room.messages if m[0] not in skip][-history:]
    while len(msgs) > 1 and sum(len(n) + len(t) + 3 for n, t in msgs) > chars:
        msgs = msgs[1:]
    return "\n".join(f"[{n}] " + t.replace("\n", " ") for n, t in msgs) or "（まだ何もありません）"


def deal(names, fixed, wolves, rng):
    """The roles: `fixed` ({name: role}) as given, the rest at random, so
    that there are `wolves` werewolves and one seer (with 4 or more)."""
    roles = dict(fixed)
    free = [n for n in names if n not in roles]
    rng.shuffle(free)
    want = ["wolf"] * max(0, wolves - list(roles.values()).count("wolf"))
    if len(names) >= 4 and "seer" not in roles.values():
        want.append("seer")
    for n in free:
        roles[n] = want.pop(0) if want else "villager"
    return roles


def winner(players):
    wolves = sum(p.alive and p.role == "wolf" for p in players)
    others = sum(p.alive and p.role != "wolf" for p in players)
    if wolves == 0:
        return "village"
    if wolves >= others:
        return "wolves"
    return None


class Talker(Member):
    """A player in the day's talk: a member of kiri_chat.py that stops when
    the GM ends the talk, spends from the game's budget, and is told what
    it may know."""

    def __init__(self, game, player, stop, cap):
        super().__init__(player.sess, game.args, player.name, None, player.model, game.paths["day"], player.system)
        self.game, self.player, self.stop, self.cap = game, player, stop, cap
        self.file = player.rooms["day"]

    def ask(self, prompt):
        # Its share of the day's talk said: it listens (and costs nothing).
        if self.said >= self.cap:
            return {"action": "pass", "text": ""}
        return super().ask(prompt)

    def look(self):
        if self.stop.is_set():
            raise Stop("the talk is over")
        return super().look()

    def left(self):
        return self.game.left()

    def spend(self, cost):
        self.game.spend(cost)

    def context(self, room):
        return super().context(room) + self.game.secrets(self.player)

    def say(self, *args):
        if not self.game.args.quiet:
            super().say(*args)


class Game:
    def __init__(self, args, sock, cast):
        self.args, self.sock = args, sock
        self.rng = random.Random(args.seed)
        self.lock = threading.Lock()
        self.spent, self.day, self.phase, self.won = 0.0, 0, "setup", None
        self.home = tempfile.mkdtemp(prefix="kiri-wolf-")
        self.sess = Session(sock)
        self.sess.call("hello", name=GM, role="agent")
        cwd = self.sess.call("subscribe").get("cwd") or os.getcwd()
        self.dir = os.path.join(cwd, ".kiri", "chat", args.game)
        self.players = [Player(n, d, args.model if args.model is not None else (m or "haiku")) for n, d, m in cast]
        if args.human:
            self.players.append(Player(args.human, "", None, human=True))
        names = [p.name for p in self.players]
        if len(set(names)) != len(names) or GM in names:
            raise SystemExit(f"the players need names of their own, and none named {GM}")
        fixed = {}
        for item in filter(None, (args.roles or "").split(",")):
            n, _, r = item.partition("=")
            if n not in names or r not in ROLES:
                raise SystemExit(f"--roles: {item}: a player's name = wolf, seer or villager")
            fixed[n] = r
        wolves = args.wolves or (1 if len(names) <= 6 else 2)
        for n, r in deal(names, fixed, wolves, self.rng).items():
            self.by(n).role = r
        # The name of the person's paragraphs (a paragraph with no `### `).
        self.human = args.human or "人"
        self.paths = {k: os.path.join(self.dir, f"{k}.md") for k in ("day", "wolves", "gm")}
        self.rooms = {k: RoomFile(self.sess, p, self.human) for k, p in self.paths.items()}
        self.you = RoomFile(self.sess, os.path.join(self.dir, f"{args.human}.md"), self.human) if args.human else None

    def by(self, name):
        return next(p for p in self.players if p.name == name)

    def living(self, but=None):
        return [p for p in self.players if p.alive and p is not but]

    def left(self):
        with self.lock:
            return self.args.budget - self.spent

    def spend(self, cost):
        with self.lock:
            self.spent += cost

    # ---- the rooms -----------------------------------------------------------
    def gm(self, room, text):
        (room if isinstance(room, RoomFile) else self.rooms[room]).post(f"### {GM} {time.strftime('%H:%M')}\n{text}")

    def record(self, text):
        self.gm("gm", text)
        if not self.args.quiet:
            say(GM, text.replace("\n", " / "))

    def dump(self):
        state = {
            "game": self.args.game, "phase": self.phase, "day": self.day, "winner": self.won,
            "rooms": {"day": "day.md", "wolves": "wolves.md", "gm": "gm.md",
                      "you": f"{self.args.human}.md" if self.args.human else None},
            "players": [{"name": p.name, "role": p.role, "role_name": ROLES[p.role], "alive": p.alive, "how": p.how,
                         "human": p.human} for p in self.players],
        }
        tmp = os.path.join(self.dir, ".game.json.tmp")
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(state, f, ensure_ascii=False, indent=1)
        os.replace(tmp, os.path.join(self.dir, "game.json"))

    def wait(self, seconds):
        """Wait for a change in kiri for up to `seconds`."""
        if self.sess.next(seconds) is not None:
            while self.sess.next(0) is not None:
                pass

    def answer(self, room, after, command, who, choices):
        """The name in the first paragraph `/command name` of `who` in
        `room` after its `after` messages, once there is one; None after
        --human-timeout."""
        pat = re.compile(rf"^/{command}\s+(\S+)")
        end = time.time() + self.args.human_timeout
        while time.time() < end:
            for n, t in room.look()[0].messages[after:]:
                m = pat.match(t.strip())
                if n == who and m and m[1] in choices:
                    return m[1]
            self.wait(min(0.5, max(end - time.time(), 0)))
        return None

    # ---- asking the players ------------------------------------------------------
    def secrets(self, p):
        """What player `p` may know, but for the day room: read through its
        own connection, from the rooms it may read (`Player.rooms`)."""
        now = f"{self.day} 日目の夜" if self.phase == "night" else f"{self.day + 1} 日目の昼"
        out = [f"\nゲームの今: {now}。生きている人: {'、'.join(x.name for x in self.living())}。"]
        gone = [f"{x.name}（{x.how}）" for x in self.players if not x.alive]
        if gone:
            out.append(f"脱落した人: {'、'.join(gone)}。")
        out.append(f"あなたの役職: {ROLES[p.role]}。")
        if p.role == "wolf":
            mates = [x.name for x in self.players if x.role == "wolf" and x is not p]
            out.append(f"仲間の人狼: {'、'.join(mates) if mates else 'いない（あなただけ）'}。")
            room = p.rooms["wolves"].look()[0]
            out.append(f"人狼の部屋の会話（あなたと仲間だけが知っている）:\n{log_of(room, 20, 3000)}")
        if p.role == "seer":
            out.append("あなたの占いの結果: " + ("、".join(p.notes) if p.notes else "まだない") + "。")
        return "\n".join(out) + "\n"

    def view(self, p):
        room = p.rooms["day"].look()[0]
        return (f"昼の部屋の会話（古い順）:\n{log_of(room, self.args.history, self.args.chars)}\n"
                + self.secrets(p))

    def ask(self, p, question, schema):
        left = self.left()
        if left < 0.005:
            raise Over(f"the budget (${self.args.budget:.2f}) is spent")
        got, cost, why = claude_json(self.args.cmd, p.system, self.view(p) + "\n" + question, schema, p.model, left,
                                     self.home, self.args.timeout)
        self.spend(cost)
        if why:
            say(p.name, why)
        return got

    def choose(self, p, question, choices, extra=None):
        """`p`'s choice among `choices` (names) by Claude, or drawn."""
        props = {"target": {"type": "string", "enum": choices}, **(extra or {})}
        got = self.ask(p, question, {"type": "object", "properties": props, "required": ["target"]}) or {}
        if got.get("target") not in choices:
            got["target"] = self.rng.choice(choices)
            got["drawn"] = True
        return got

    # ---- the game --------------------------------------------------------------
    def setup(self):
        names = [p.name for p in self.players]
        wolves = [p.name for p in self.players if p.role == "wolf"]
        rules = (f"人狼のゲームです。プレイヤーは {'、'.join(names)} の {len(names)} 人で、人狼が {len(wolves)} 人、"
                 f"占い師が {sum(p.role == 'seer' for p in self.players)} 人います。夜に人狼が 1 人を襲い、占い師が 1 人を占います。"
                 "昼に話し合い、投票で 1 人を処刑します。")
        self.rooms["day"].create(f"# {self.args.game}（昼の部屋）\n\n{rules}")
        self.rooms["wolves"].create(f"# {self.args.game}（人狼の部屋）\n\n人狼: {'、'.join(wolves)}。夜にここで相談します。")
        self.rooms["gm"].create(f"# {self.args.game}（GM の記録）\n\n見物する人のための記録です。役職と夜の行動をすべて書きます。")
        self.record("役職: " + "、".join(f"{p.name}={ROLES[p.role]}" + ("（人）" if p.human else "") for p in self.players))
        for p in self.players:
            role = ROLE_TEXT[p.role]
            if p.role == "wolf":
                mates = [x.name for x in self.players if x.role == "wolf" and x is not p]
                role += f" 仲間の人狼は {'、'.join(mates) if mates else 'いません（あなただけ）'}。"
            if p.human:
                self.you.create(f"# {p.name} さんの部屋\n\nGM からあなただけへの知らせです。{role}")
                continue
            p.system = SYSTEM.format(name=p.name, persona=p.persona or "（とくになし）", role=role)
            p.sess = Session(self.sock)
            p.sess.call("hello", name=p.name, role="agent")
            p.sess.call("subscribe")
            # The day room for everyone, the werewolves' room for them, and nothing else.
            p.rooms = {"day": RoomFile(p.sess, self.paths["day"], self.human)}
            if p.role == "wolf":
                p.rooms["wolves"] = RoomFile(p.sess, self.paths["wolves"], self.human)
        self.dump()

    def night(self):
        self.phase = "night"
        self.dump()
        self.gm("day", f"{self.day} 日目の夜になりました。人狼と占い師が動きます。")
        wolves = [p for p in self.living() if p.role == "wolf"]
        prey = [p.name for p in self.living() if p.role != "wolf"]
        picks = []
        for w in wolves:
            if w.human:
                self.gm(self.you, f"{self.day} 日目の夜です。襲う相手を `/kill 名前` と書いてください（候補: {'、'.join(prey)}）。")
                got = self.answer(self.you, len(self.you.look()[0].messages), "kill", w.name, prey)
                picks.append(got or self.rng.choice(prey))
                self.record(f"{self.day} 日目の夜: {w.name}（人）が {picks[-1]} を選んだ" + ("" if got else "（時間切れのくじ）"))
                continue
            got = self.choose(w, "夜です。今夜、誰を襲いますか。target に名前を、text に仲間への短い言葉"
                                 "（人狼の部屋に書かれ、仲間だけが読みます）を入れてください。",
                              prey, {"text": {"type": "string"}})
            if str(got.get("text") or "").strip():
                w.rooms["wolves"].post(f"### {w.name} {time.strftime('%H:%M')}\n{got['text'].strip()}")
            picks.append(got["target"])
            self.record(f"{self.day} 日目の夜: {w.name} が {got['target']} を選んだ" + ("（くじ）" if got.get("drawn") else ""))
        victim = None
        if picks:
            count = collections.Counter(picks)
            top = max(count.values())
            victim = self.by(self.rng.choice(sorted(n for n, c in count.items() if c == top)))
        for s in [p for p in self.living() if p.role == "seer"]:
            others = [p.name for p in self.living(but=s)]
            if s.human:
                self.gm(self.you, f"占う相手を `/see 名前` と書いてください（候補: {'、'.join(others)}）。")
                target = self.answer(self.you, len(self.you.look()[0].messages), "see", s.name, others)
                target = target or self.rng.choice(others)
            else:
                target = self.choose(s, "夜です。今夜、誰を占いますか。target に名前を入れてください。", others)["target"]
            wolf = self.by(target).role == "wolf"
            s.notes.append(f"{self.day} 日目の夜に {target} を占った: {'人狼' if wolf else '人狼ではない'}")
            if s.human:
                self.gm(self.you, f"{target} は{'人狼です' if wolf else '人狼ではありません'}。")
            self.record(f"{self.day} 日目の夜: 占い師 {s.name} が {target} を占った: {'人狼' if wolf else '人狼ではない'}")
        if victim:
            victim.alive, victim.how = False, f"{self.day} 日目の夜に襲われた"
            self.close(victim)
        return victim

    def morning(self, victim):
        self.phase = "day"
        self.dump()
        living = self.living()
        what = f"{victim.name} が無残な姿で見つかりました。" if victim else "誰も襲われませんでした。"
        self.gm("day", f"{self.day + 1} 日目の朝です。{what}生きているのは {'、'.join(p.name for p in living)} の {len(living)} 人です。"
                       + ("" if winner(self.players) else "話し合ってください。"))

    def talk(self):
        stop = threading.Event()
        start = len(self.rooms["day"].look()[0].messages)
        limit = self.args.talk or 2 * len(self.living())
        # No one player takes the whole talk: each says its share and one more.
        cap = -(-limit // len(self.living())) + 1
        talkers = [Talker(self, p, stop, cap) for p in self.living() if not p.human]
        threads = [threading.Thread(target=self.run_talker, args=(t,), daemon=True) for t in talkers]
        for t in threads:
            t.start()
        end = time.time() + self.args.day_seconds
        while time.time() < end:
            said = [m for m in self.rooms["day"].look()[0].messages[start:] if m[0] != GM]
            if len(said) >= limit:
                break
            self.wait(min(0.5, max(end - time.time(), 0)))
        stop.set()
        for t in threads:
            t.join(timeout=self.args.timeout + 5)

    def run_talker(self, t):
        try:
            t.run()
        except (Stop, Gone):
            pass
        except RuntimeError as e:
            say(t.name, f"kiri said: {e}")
        finally:
            try:
                t.hello()
            except (Gone, OSError, RuntimeError):
                pass

    def vote(self):
        self.phase = "vote"
        self.dump()
        living = self.living()
        human = next((p for p in living if p.human), None)
        self.gm("day", "話し合いの時間は終わりです。処刑する人に投票してください。"
                       + (f"{human.name} さんは `/vote 名前` と書いてください。" if human else ""))
        after = len(self.rooms["day"].look()[0].messages)
        votes = {}
        reasons = {}

        def one(p):
            choices = [x.name for x in self.living(but=p)]
            try:
                got = self.choose(p, "投票の時間です。処刑したい人を target に、短い理由を reason に入れてください。",
                                  choices, {"reason": {"type": "string"}})
            except Over:
                got = {"target": self.rng.choice(choices), "drawn": True}
            votes[p.name] = got["target"]
            reasons[p.name] = ("（くじ）" if got.get("drawn") else "") + str(got.get("reason") or "")

        threads = [threading.Thread(target=one, args=(p,)) for p in living if not p.human]
        for t in threads:
            t.start()
        if human:
            got = self.answer(self.rooms["day"], after, "vote", human.name, [x.name for x in self.living(but=human)])
            votes[human.name] = got or self.rng.choice([x.name for x in self.living(but=human)])
            reasons[human.name] = "" if got else "（時間切れのくじ）"
        for t in threads:
            t.join()
        if self.left() < 0.005:
            raise Over(f"the budget (${self.args.budget:.2f}) is spent")
        count = collections.Counter(votes.values())
        top = max(count.values())
        tied = sorted(n for n, c in count.items() if c == top)
        out = self.by(self.rng.choice(tied))
        lines = "、".join(f"{p.name}→{votes[p.name]}" for p in living if p.name in votes)
        how = f"同数のため、くじで {out.name} に決まりました。" if len(tied) > 1 else f"最も多いのは {out.name}（{top} 票）です。"
        self.gm("day", f"投票の結果: {lines}。{how}{out.name} が処刑されました。")
        self.record(f"{self.day + 1} 日目の投票: " + "、".join(f"{n}→{v}（{reasons.get(n) or '理由なし'}）" for n, v in votes.items()))
        out.alive, out.how = False, f"{self.day + 1} 日目に処刑された"
        self.close(out)

    def close(self, p):
        """A player out of the game leaves kiri."""
        if p.sess:
            try:
                p.sess.sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def end(self, why=None):
        self.phase = "end"
        if why:
            text = f"ゲームはここで止まります（{why}）。"
        else:
            text = f"ゲームが終わりました。{'村人の側' if self.won == 'village' else '人狼'}の勝ちです。"
        roles = "、".join(f"{p.name}: {ROLES[p.role]}" for p in self.players)
        notes = [n for p in self.players for n in p.notes]
        self.gm("day", f"{text}\n役職: {roles}。" + (f"\n占いの結果: {'、'.join(notes)}。" if notes else ""))
        self.record(f"{text} 使った費用: ${self.spent:.3f}")
        self.dump()

    def play(self):
        self.setup()
        try:
            while True:
                self.day += 1
                victim = self.night()
                self.morning(victim)
                self.won = winner(self.players)
                if self.won:
                    break
                self.talk()
                self.vote()
                self.won = winner(self.players)
                if self.won:
                    break
            self.end()
        except Over as e:
            self.end(str(e))
        finally:
            for p in self.players:
                self.close(p)
            shutil.rmtree(self.home, ignore_errors=True)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Werewolf in kiri's chat rooms (#164).")
    ap.add_argument("game", help="the game's name: its rooms are .kiri/chat/<game>/")
    ap.add_argument("--cast", required=True, help="the players: a Markdown file of `## name` sections")
    ap.add_argument("--human", help="a person plays too, under this name")
    ap.add_argument("--roles", help="some roles fixed: name=wolf,name=seer,…")
    ap.add_argument("--wolves", type=int, default=0, help="werewolves (default: 1 up to 6 players, else 2)")
    ap.add_argument("--seed", type=int, help="the seed of the draws (roles, ties)")
    ap.add_argument("--talk", type=int, default=0, help="messages of a day's talk (default: twice the living)")
    ap.add_argument("--day-seconds", type=float, default=600.0, help="seconds a day's talk lasts at most")
    ap.add_argument("--human-timeout", type=float, default=300.0, help="seconds the person has for a vote or a night's action")
    ap.add_argument("--socket", help="the session's socket (default: the `kiri --listen` session working in this directory)")
    ap.add_argument("--cmd", default="claude", help="the Claude Code to run (a command line)")
    ap.add_argument("--model", help="the model of every player (default: the cast's, else haiku; empty: Claude Code's)")
    ap.add_argument("--budget", type=float, default=3.0, help="dollars the game spends at most")
    ap.add_argument("--cps", type=float, default=4.0, help="characters a second a player types")
    ap.add_argument("--delay", type=float, default=3.0, help="seconds at most a player waits before it reads a change")
    ap.add_argument("--poll", type=float, default=1.0, help="seconds between looks at the person's draft")
    ap.add_argument("--pace", type=float, default=1.0, help="what the players' waits are multiplied by")
    ap.add_argument("--history", type=int, default=40, help="the last messages given to Claude")
    ap.add_argument("--chars", type=int, default=8000, help="characters of the messages given to Claude at most")
    ap.add_argument("--timeout", type=float, default=120.0, help="seconds one answer of Claude may take")
    ap.add_argument("--quiet", action="store_true", help="say less")
    args = ap.parse_args(argv)
    args.max_messages = 0
    cast = personas(open(args.cast, encoding="utf-8").read())
    if len(cast) + bool(args.human) < 3:
        sys.exit(f"{args.cast}: a game needs 3 players or more")
    sock = args.socket or find_session(os.getcwd())
    if not sock:
        sys.exit("no `kiri --listen` session works in this directory: start one, or give --socket")
    args.socket = sock
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, lambda *_: sys.exit(0))
    try:
        Game(args, sock, cast).play()
    except Gone:
        say(GM, "kiri closed the session")
    except (OSError, RuntimeError) as e:
        sys.exit(f"kiri_wolf: {e}")
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
