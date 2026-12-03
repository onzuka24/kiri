#!/usr/bin/env python3
"""The branch of the checkout, and its draft pull request, for a deep fog (#123, #145).

In the deep fog (#75, #88) nobody commits until the end, when the whole
change becomes one commit. So the pull request can be opened when the fog
comes, and each member writes their own part of the PR's description while
they work. The last one puts the fog's diff on the branch as one commit.

The pull request is the branch's, not one task's: work in a fog mixes, and
everyone who changes something while it lasts is in its diff, whatever
their task (a session that only edits is told so on its first edit). The
agents' own commits (kiri_commit, #141) go on the same branch and pull
request.

The branch is the one checked out (#145): there is one working tree, and
no other worktree is made. On the remote's default branch, a new branch is
made from the same commit and checked out (no file changes); on any other
branch, the work goes on that branch. Commits move HEAD and the index, so
what is committed no longer shows as a change in the working tree.

    kiri_fog_pr.py start [--title "..."] [--branch fog/x] [--base main]
        The checkout's branch (on the default branch: a new one, --branch
        or fog/<date>-<time>, checked out), its draft pull request (opened
        if there is none: on a branch with no commits of its own, after an
        empty commit, as GitHub opens no pull request for a branch with no
        commits), and the description's draft file. Says the branch, the
        pull request and the draft. The title defaults to "deep fog <date>".
    kiri_fog_pr.py show
        The fog's pull request and draft file, if there is one.
    kiri_fog_pr.py note
        Put the draft file on the pull request as its description.
    kiri_fog_pr.py finish --diff FILE [--diff FILE2] [-m MESSAGE] [--title T]
        Put the fog's diff (what kiri_fog answers when it clears, saved in a
        file by the bridge) on the branch as one commit (in place of the
        empty one), push it, move HEAD and the index to it, and put the
        draft on the pull request (and `--title` as its title, for all that
        went in). The pull request stays a draft. The fixes made after the
        fog cleared are not in its diff: make them in a fog of their own and
        give its diff too, after the first.
    kiri_fog_pr.py drop
        Forget the fog's pull request (it and the branch stay).
    kiri_fog_pr.py rules
        The repository's rules as kiri_commit and `start` use them (#202):
        `.kiri/git.json` with what it does not give filled in, and the pull
        request template the description starts from; what is wrong with
        the file, if anything (exit 1).
    kiri_fog_pr.py sync [--log]
        Put the checkout where it belongs (#133, #145). When the branch's
        pull request was merged: onto the default branch as the remote has
        it, and the branch is deleted. When the remote has more of the
        branch: up to it. A file left as it was gets the new text, one that
        has it already stays, one changed since stays and is named; then
        HEAD and the index move (`git reset`, not `--hard`). Nothing
        changes when one end has commits the other has not, or the index
        has changes. `start`, `finish` and kiri_commit run it first, and
        the plugin's SessionStart hook in the background (`--log`: into
        `<git dir>/kiri/sync.log`).

The fog's commit is made with a temporary index from its diff, so what was
in the working tree before the fog does not go in: it stays a change.

A repository may have its own rules for this (#201), in `.kiri/git.json`
at its top (committed, for everyone), read from the disk each time:

    {"branch": "feature/{date}-{agent}", "fog_branch": "fog/{date}",
     "push": true, "pr": {"draft": true, "title": "kiri: {day}"}}

`branch` and `fog_branch` name the branch made on the default branch (by
kiri_commit and by `start`), with `{date}` (20261203), `{time}` (100103),
`{day}` (2026-12-03) and `{agent}` (the bridge's name; `fog` for `start`)
filled in. `push: false`: kiri_commit commits on the checkout (on the
default branch, on a new `branch` when one is given) and pushes nothing,
and `start` opens no pull request. `pr.draft` and `pr.title`: whether the
pull request opens as a draft, and kiri_commit's title for it. Whatever
is not given is as above, kiri's own. The description starts from the
repository's pull request template (`.github/pull_request_template.md`)
when it has one.

The draft is a file outside the working tree (`<git dir>/kiri/pr/`), which
the members edit through kiri like any other file: an edit is refused when
the text it replaces has changed, so nobody's part is lost, and the file
always holds everyone's parts, so whoever puts it on the pull request last
loses nothing either. Only the standard library is used; `gh` must be on
PATH and logged in.
"""

import argparse, fcntl, json, os, re, subprocess, sys, tempfile, time

NOTE = """<!-- kiri (#123, #145): the draft pull request of this branch. Each agent's kiri_commit adds its part under "Parts".
In a deep fog, everyone who changes something, whatever their task, writes their own part there through kiri (kiri_replace
with save: true: replace the "parts end" line with your part followed by that line, with `Closes #N` for an issue it
settles) and keeps the others' parts. The person writes the summary and the title before it is ready.
`kiri_fog_pr.py note` puts this file on the pull request. -->"""
END = "<!-- parts end: add yours above this line -->"
TEMPLATE = f"{NOTE}\n\n## Summary\n\n(to write before it is ready)\n\n## Parts\n\n{END}\n"

# The repository's own rules (#201): `.kiri/git.json`, over these.
CONFIG = ".kiri/git.json"
DEFAULTS = {"branch": "kiri/{date}-{time}", "fog_branch": "fog/{date}-{time}", "push": True,
            "pr": {"draft": True, "title": "kiri: {day}"}}
FILLED = ("date", "time", "day", "agent")
# Where GitHub looks for a pull request template.
PR_TEMPLATES = (".github/pull_request_template.md", ".github/PULL_REQUEST_TEMPLATE.md", "pull_request_template.md",
                "PULL_REQUEST_TEMPLATE.md", "docs/pull_request_template.md", "docs/PULL_REQUEST_TEMPLATE.md")

BUSY = ("MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "BISECT_LOG")


class Fail(Exception):
    pass


def run(args, cwd, env=None, input=None, check=True):
    p = subprocess.run(args, cwd=cwd, env=None if env is None else {**os.environ, **env}, input=input,
                       capture_output=True, text=True)
    if check and p.returncode != 0:
        raise Fail(f"{' '.join(args[:3])} failed: {(p.stderr or p.stdout).strip()}")
    return p


def git(cwd, *args, **kw):
    return run(["git", *args], cwd, **kw)


class Repo:
    def __init__(self, cwd):
        p = git(cwd, "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir", "--absolute-git-dir", check=False)
        if p.returncode != 0:
            raise Fail("not in a git repository")
        self.top, common, gitdir = p.stdout.splitlines()
        self.gitdirs = [os.path.realpath(common), os.path.realpath(gitdir)]
        self.dir = os.path.join(common, "kiri", "pr")
        self.state = os.path.join(self.dir, "current.json")

    def git(self, *args, **kw):
        return git(self.top, *args, **kw)

    def g(self, *args, check=True, input=None):
        """git on the real index: not the temporary one of a commit being
        made by hand (GIT_INDEX_FILE in the environment)."""
        env = {k: v for k, v in os.environ.items() if k not in ("GIT_INDEX_FILE", "GIT_DIR", "GIT_WORK_TREE")}
        p = subprocess.run(["git", *args], cwd=self.top, env=env, input=input, capture_output=True, text=True)
        if check and p.returncode != 0:
            raise Fail(f"git {args[0]} failed: {(p.stderr or p.stdout).strip()}")
        return p

    def current(self):
        try:
            with open(self.state) as f:
                return json.load(f)
        except FileNotFoundError:
            return None


def current(cwd):
    """The fog's pull request for the repository at `cwd`, or None (for the
    bridge: it never fails)."""
    try:
        return Repo(cwd).current()
    except (Fail, OSError, ValueError):
        return None


def describe(pr):
    return f"branch: {pr['branch']} (on {pr['remote']}, base {pr['base']})\npull request: {pr['url']}\ndraft: {pr['draft']}"


def branch_of(repo):
    """The checked-out branch, or "" (HEAD detached)."""
    return repo.g("symbolic-ref", "-q", "--short", "HEAD", check=False).stdout.strip()


def remote_of(repo, branch):
    return repo.g("config", f"branch.{branch}.remote", check=False).stdout.strip() or "origin"


def default_branch(repo, remote="origin"):
    p = repo.g("symbolic-ref", "--short", f"refs/remotes/{remote}/HEAD", check=False)
    return p.stdout.strip().split("/", 1)[1] if p.returncode == 0 and "/" in p.stdout else "main"


def settings(repo):
    """The repository's rules for branches and pull requests (#201):
    `.kiri/git.json` at its top, on the disk, over DEFAULTS, with `given`
    (the keys it gives). Fail when it is not as it should be: what is
    wrong, and nothing is done."""
    path = os.path.join(repo.top, CONFIG)
    try:
        with open(path) as f:
            got = json.load(f)
    except FileNotFoundError:
        got = {}
    except (OSError, ValueError) as e:
        raise Fail(f"{CONFIG} cannot be read: {e}")
    wrong = []
    if not isinstance(got, dict):
        raise Fail(f"{CONFIG} is not a JSON object")
    kinds = {"branch": str, "fog_branch": str, "push": bool, "pr": dict}
    for k, v in got.items():
        if k not in kinds:
            wrong.append(f"{k}: not a setting (there are {', '.join(kinds)})")
        elif not isinstance(v, kinds[k]):
            wrong.append(f"{k}: should be a {kinds[k].__name__}")
    pr = got.get("pr") if isinstance(got.get("pr"), dict) else {}
    for k, v in pr.items():
        if k not in ("draft", "title"):
            wrong.append(f"pr.{k}: not a setting (there are draft, title)")
        elif not isinstance(v, bool if k == "draft" else str):
            wrong.append(f"pr.{k}: should be a {'bool' if k == 'draft' else 'str'}")
    for k, v in [("branch", got.get("branch")), ("fog_branch", got.get("fog_branch")), ("pr.title", pr.get("title"))]:
        if isinstance(v, str):
            unknown = set(re.findall(r"\{(\w*)\}", v)) - set(FILLED)
            if unknown or not v.strip():
                wrong.append(f"{k}: " + (f"{{{', '.join(sorted(unknown))}}} is not filled in (there are {{{'}, {'.join(FILLED)}}})"
                                         if unknown else "empty"))
    if wrong:
        raise Fail(f"{CONFIG} is not right: " + "; ".join(wrong))
    out = {**DEFAULTS, **{k: v for k, v in got.items() if k != "pr"}, "pr": {**DEFAULTS["pr"], **pr}}
    out["given"] = set(got)
    return out


def settings_at(cwd):
    """`settings` of the repository at `cwd`, or None (for the bridge's
    hints: it never fails)."""
    try:
        return settings(Repo(cwd))
    except (Fail, OSError):
        return None


def fill(pattern, agent=""):
    """`pattern` with its `{date}` `{time}` `{day}` and `{agent}` filled in
    (the agent's name as a branch may have it)."""
    now = time.localtime()
    agent = re.sub(r"[^A-Za-z0-9._-]+", "-", agent or "").strip("-.") or "agent"
    values = {"date": time.strftime("%Y%m%d", now), "time": time.strftime("%H%M%S", now),
              "day": time.strftime("%Y-%m-%d", now), "agent": agent}
    return re.sub(r"\{(\w+)\}", lambda m: values.get(m.group(1), m.group(0)), pattern)


def template_of(repo):
    """The repository's pull request template: (path from the top, text), or None."""
    for rel in PR_TEMPLATES:
        try:
            with open(os.path.join(repo.top, rel)) as f:
                own = f.read().strip()
        except OSError:
            continue
        if own:
            return rel, own
    return None


def rules(repo):
    """`rules`: what kiri_commit and `start` go by (#202)."""
    s = settings(repo)
    given = sorted(s.pop("given"))
    print(f"{CONFIG}: " + (f"gives {', '.join(given)}" if given else "none here (kiri's own rules)"))
    print(json.dumps(s, indent=2, ensure_ascii=False))
    print("for example: branch " + fill(s["branch"], "agent-1") + ", fog branch " + fill(s["fog_branch"], "fog")
          + (", pull request " + repr(fill(s["pr"]["title"], "agent-1")) + (" (draft)" if s["pr"]["draft"] else "")
             if s["push"] else ", nothing pushed and no pull request"))
    own = template_of(repo)
    print(f"pull request template: {own[0]}" if own else "pull request template: none (kiri's own)")


def template(repo):
    """The first text of a branch's description: the repository's pull
    request template (#201) under kiri's note, then the parts; else kiri's
    own."""
    own = template_of(repo)
    return f"{NOTE}\n\n{own[1]}\n\n## Parts\n\n{END}\n" if own else TEMPLATE


def pr_of(repo, branch):
    """(url, state) of the branch's pull request, or (None, None)."""
    p = run(["gh", "pr", "view", branch, "--json", "url,state"], repo.top, check=False)
    try:
        got = json.loads(p.stdout) if p.returncode == 0 else {}
    except ValueError:
        got = {}
    return got.get("url"), got.get("state")


def draft_of(repo, branch):
    return os.path.join(repo.dir, branch.replace("/", "%") + ".md")


def ancestor(repo, a, b):
    return repo.g("merge-base", "--is-ancestor", a, b, check=False).returncode == 0


def unsteady(repo, branch):
    """Why HEAD may not move now, or None."""
    busy = [n for n in BUSY if os.path.exists(os.path.join(repo.gitdirs[1], n))]
    if busy:
        return f"{branch}: a {busy[0]} is in progress"
    if repo.g("diff", "--cached", "--quiet", "HEAD", check=False).returncode != 0:
        return f"{branch}: the index has changes"
    return None


def track(repo, remote, branch):
    """The branch's upstream: the remote's branch of the same name."""
    if repo.g("config", f"branch.{branch}.merge", check=False).stdout.strip() != f"refs/heads/{branch}":
        repo.g("branch", "-q", f"--set-upstream-to={remote}/{branch}", branch, check=False)


def push(repo, remote, branch, commit, lease=None):
    lease = [f"--force-with-lease=refs/heads/{branch}:{lease}"] if lease else []
    return repo.g("push", "-q", *lease, remote, f"{commit}:refs/heads/{branch}", check=False)


def move(repo, old, new, branch=None):
    """HEAD and the index from `old` (the commit the working tree is of) to
    `new`, onto `branch` if given (made or moved to `new`), keeping the
    working tree's own changes: a file as it was at `old` gets `new`'s
    text, one that has it already stays, one changed since stays. What it
    did, to say."""
    names = repo.g("diff", "--name-only", "--no-renames", "-z", old, new).stdout.split("\0")[:-1]

    def blobs(commit):
        out = {}
        if not names:
            return out
        for row in repo.g("ls-tree", "-r", "-z", "--full-tree", commit, "--", *names).stdout.split("\0")[:-1]:
            meta, name = row.split("\t", 1)
            mode, _, sha = meta.split()
            out[name] = (mode, sha)
        return out
    was, now = blobs(old), blobs(new)
    plain = [n for n in names if os.path.isfile(os.path.join(repo.top, n)) and not os.path.islink(os.path.join(repo.top, n))]
    shas = repo.g("hash-object", "--stdin-paths", input="".join(n + "\n" for n in plain)).stdout.split() if plain else []
    here = dict(zip(plain, shas))
    update, remove, already, left = [], [], [], []
    for n in names:
        path = os.path.join(repo.top, n)
        w = here.get(n) if n in here else (None if not os.path.lexists(path) else "?")
        o, t = was.get(n), now.get(n)
        special = any(x and x[0] in ("120000", "160000") for x in (o, t))
        if not special and w == (t and t[1]):
            already.append(n)
        elif not special and w == (o and o[1]):
            (update if t else remove).append(n)
        else:
            left.append(n)
    if branch:
        repo.g("update-ref", f"refs/heads/{branch}", new)
        repo.g("symbolic-ref", "HEAD", f"refs/heads/{branch}")
    repo.g("reset", "-q", new)
    if update:
        repo.g("checkout", "-q", "--pathspec-from-file=-", "--pathspec-file-nul", input="".join(n + "\0" for n in update))
    for n in remove:
        os.remove(os.path.join(repo.top, n))
    said = f"{len(names)} file(s): {len(already)} were so in the working tree already, {len(update) + len(remove)} brought up"
    if left:
        said += f"; changed here too, the working tree's kept (see git diff): {', '.join(left)}"
    return said


def leave(repo, branch, remote, base, url):
    """The branch's pull request was merged: onto the base as the remote has
    it, and the branch is deleted."""
    why = unsteady(repo, branch)
    if why:
        return False, f"{why}: still on it, though its pull request {url} was merged"
    new = repo.g("rev-parse", f"refs/remotes/{remote}/{base}").stdout.strip()
    mine = repo.g("rev-parse", "-q", "--verify", f"refs/heads/{base}", check=False).stdout.strip()
    if mine and not ancestor(repo, mine, new):
        return False, f"{base} has commits that {remote}/{base} has not: still on {branch}, though its pull request {url} was merged"
    said = move(repo, repo.g("rev-parse", "HEAD").stdout.strip(), new, base)
    track(repo, remote, base)
    repo.g("branch", "-q", "-D", branch, check=False)
    shared = os.path.join(repo.dir, "shared.json")
    try:
        with open(shared) as f:
            if json.load(f).get("branch") == branch:
                os.remove(shared)
    except (OSError, ValueError):
        pass
    return True, f"{branch}: its pull request {url} was merged; on {base} at {new[:9]} now, {branch} deleted, {said}"


def adopt(repo, base, remote):
    """On the base, with the branch the agents committed to before #145 still
    open (`shared.json`: kiri_commit left HEAD where it was then): onto it.
    None when there is no such branch."""
    try:
        with open(os.path.join(repo.dir, "shared.json")) as f:
            other = json.load(f).get("branch")
    except (OSError, ValueError):
        return None
    if not other or other == base:
        return None
    new = repo.g("rev-parse", "-q", "--verify", f"refs/remotes/{remote}/{other}", check=False).stdout.strip()
    if not new:
        return None
    url, state = pr_of(repo, other)
    if state != "OPEN":
        return None
    why = unsteady(repo, base)
    if why:
        return False, f"{why}: not onto {other}, whose pull request {url} is open"
    old = repo.g("rev-parse", "HEAD").stdout.strip()
    mine = repo.g("rev-parse", "-q", "--verify", f"refs/heads/{other}", check=False).stdout.strip()
    if not ancestor(repo, old, new) or (mine and not ancestor(repo, mine, new)):
        return False, f"{base}: not onto {other} (its pull request {url} is open): one has commits the other has not"
    said = move(repo, old, new, other)
    track(repo, remote, other)
    return True, f"{base}: onto {other} at {new[:9]}, whose pull request {url} is open, {said}"


def sync(repo):
    """`sync`: (whether HEAD moved or a file wants a look, what to say)."""
    branch = branch_of(repo)
    if not branch:
        return False, "not on a branch: nothing to bring up"
    kiri = os.path.dirname(repo.dir)
    os.makedirs(kiri, exist_ok=True)
    with open(os.path.join(kiri, "sync.lock"), "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False, "another sync is running"
        remote = remote_of(repo, branch)
        p = repo.g("fetch", "-q", remote, check=False)
        if p.returncode != 0:
            return False, f"git fetch {remote} failed: {(p.stderr or p.stdout).strip()}"
        base = default_branch(repo, remote)
        if branch != base:
            url, state = pr_of(repo, branch)
            if state == "MERGED":
                return leave(repo, branch, remote, base, url)
            if state == "CLOSED":
                return False, f"{branch}: its pull request {url} was closed, not merged: still on it (switch by hand)"
        elif (moved := adopt(repo, base, remote)):
            return moved
        up = repo.g("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}", check=False).stdout.strip()
        if not up:
            return False, f"{branch} has no upstream: nothing to bring up"
        old, new = repo.g("rev-parse", "HEAD", "@{upstream}").stdout.split()
        if old == new:
            return False, f"{branch} is up to date with {up}"
        if not ancestor(repo, old, new):
            return False, f"{branch} has commits that {up} has not: nothing changed (pull by hand)"
        why = unsteady(repo, branch)
        if why:
            return False, f"{why}, nothing changed"
        return True, f"{branch}: {old[:9]}..{new[:9]} from {up}, {move(repo, old, new)}"


def sync_first(repo):
    """`sync` before `start`, `finish` and kiri_commit: said only when it did
    something, and never in their way."""
    try:
        moved, said = sync(repo)
    except (Fail, OSError) as e:
        moved, said = True, f"not brought up to the upstream: {e}"
    return said if moved else None


def sync_log(repo, said):
    """`sync --log`: a line in `<git dir>/kiri/sync.log`, of which the last
    200 stay."""
    path = os.path.join(os.path.dirname(repo.dir), "sync.log")
    try:
        with open(path) as f:
            lines = f.readlines()[-199:]
    except OSError:
        lines = []
    lines.append(time.strftime("%Y-%m-%d %H:%M:%S ") + said.replace("\n", " ") + "\n")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.writelines(lines)


def branch_for(repo, pattern, name=None, agent="", remote_too=True):
    """The branch to commit on (#145): the checkout's, after `sync`. On the
    remote's default branch, a new one (`name`, or `pattern` filled in,
    #201) is made there and checked out (the same commit: no file
    changes). `remote_too` false: no `sync`, and the name is only checked
    against the branches here (nothing is pushed). (branch, base, remote,
    what sync did or None)."""
    said = sync_first(repo) if remote_too else None
    branch = branch_of(repo)
    if not branch:
        raise Fail("HEAD is detached: check out a branch first")
    remote = remote_of(repo, branch)
    base = default_branch(repo, remote)
    if branch == base:
        if "{" not in pattern:   # a prefix, as before #201 (a bridge started before it)
            pattern += "{date}-{time}"
        new = name or fill(pattern, agent)
        if repo.g("check-ref-format", "--branch", new, check=False).returncode:
            raise Fail(f"{new} is not a branch name git takes (the branch of {CONFIG}?)")
        made, n = new, 1
        while (repo.g("show-ref", "-q", "--verify", f"refs/heads/{made}", check=False).returncode == 0
               or remote_too and repo.g("ls-remote", "--exit-code", "--heads", remote, f"refs/heads/{made}", check=False).returncode == 0):
            if name:
                raise Fail(f"there is a branch {name} already")
            n += 1
            made = f"{new}-{n}"
        repo.g("switch", "-q", "-c", made)
        branch = made
    elif name and name != branch:
        raise Fail(f"the checkout is on {branch}: the pull request goes on it (switch to {base} to make {name})")
    return branch, base, remote, said


def start(repo, a):
    if (pr := repo.current()):
        raise Fail(f"this repository has a fog pull request already (`drop` forgets it):\n{describe(pr)}")
    rules = settings(repo)
    if not rules["push"]:
        raise Fail(f"this repository opens no pull requests ({CONFIG} says push: false): when the fog clears, commit its "
                   "diff with git (the files in it only)")
    branch, base, remote, said = branch_for(repo, rules["fog_branch"], a.branch, "fog")
    if said:
        print(f"sync: {said}")
    base = a.base or base
    title = a.title or time.strftime("deep fog %Y-%m-%d %H:%M")
    draft = draft_of(repo, branch)
    os.makedirs(repo.dir, exist_ok=True)
    if not os.path.exists(draft):
        with open(draft, "w") as f:
            f.write(template(repo))
    url, state = pr_of(repo, branch)
    if state and state != "OPEN":
        raise Fail(f"the pull request of {branch}, {url}, is {state.lower()}: switch to {base} for a new branch")
    empty = base_commit = None
    if not url:
        repo.g("fetch", "-q", remote, f"+refs/heads/{base}:refs/remotes/{remote}/{base}", check=False)
        head = repo.g("rev-parse", "HEAD").stdout.strip()
        ahead = repo.g("rev-list", "--count", f"refs/remotes/{remote}/{base}..HEAD", check=False).stdout.strip()
        if ahead in ("", "0"):
            empty = repo.g("commit-tree", f"{head}^{{tree}}", "-p", head, "-m", f"deep fog: {title} (in progress)").stdout.strip()
            repo.g("update-ref", "HEAD", empty, head)
            base_commit = head
        p = push(repo, remote, branch, empty or head)
        if p.returncode != 0:
            if empty:
                repo.g("update-ref", "HEAD", head, empty, check=False)
            raise Fail(f"could not push {branch}: {(p.stderr or p.stdout).strip()}")
        track(repo, remote, branch)
        p = run(["gh", "pr", "create", *(["--draft"] if rules["pr"]["draft"] else []), "--base", base, "--head", branch,
                 "--title", title, "--body-file", draft], repo.top, check=False)
        if p.returncode != 0:
            if empty:
                repo.g("push", "-q", remote, f":refs/heads/{branch}", check=False)
                repo.g("update-ref", "HEAD", head, empty, check=False)
            raise Fail(f"gh pr create failed{' (the empty commit was taken back)' if empty else ''}: {(p.stderr or p.stdout).strip()}")
        url = p.stdout.strip().splitlines()[-1]
    pr = {"branch": branch, "remote": remote, "base": base, "base_commit": base_commit, "empty": empty,
          "url": url, "draft": draft, "title": title}
    with open(repo.state, "w") as f:
        json.dump(pr, f, indent=1)
    print(describe(pr))
    print("Tell the members the draft file: each writes their part there through kiri before leaving the fog.")


def need(repo):
    if not (pr := repo.current()):
        raise Fail("this repository has no fog pull request (`start` opens one)")
    return pr


def note(repo, pr):
    p = run(["gh", "pr", "edit", pr["url"], "--body-file", pr["draft"]], repo.top, check=False)
    if p.returncode != 0:
        raise Fail(f"gh pr edit failed: {(p.stderr or p.stdout).strip()}")


def files_of(diff):
    """The diff split by file: (old name, new name, the hunks' lines). The
    hunks are counted from their headers, so that a removed line starting
    with `--` is not taken for the next file."""
    out, lines, i = [], diff.splitlines(keepends=True), 0
    while i < len(lines):
        if lines[i].startswith("--- ") and i + 1 < len(lines) and lines[i + 1].startswith("+++ "):
            n = hunks_len(lines[i + 2:])
            out.append((lines[i][4:].rstrip("\n"), lines[i + 1][4:].rstrip("\n"), lines[i + 2:i + 2 + n]))
            i += 2 + n
        else:
            i += 1
    return out


def hunks_len(lines):
    """How many lines the hunks at the start of `lines` take."""
    n = 0
    while n < len(lines):
        m = re.match(r"@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@", lines[n])
        if not m:
            break
        old, new = int(m.group(1) or 1), int(m.group(2) or 1)
        n += 1
        while (old > 0 or new > 0) and n < len(lines):
            c = lines[n][:1]
            old -= c in " -"
            new -= c in " +"
            n += 1
        while n < len(lines) and lines[n].startswith("\\"):
            n += 1
    return n


def finish(repo, pr, a):
    said = sync_first(repo)
    if said:
        print(f"sync: {said}")
    diffs = [sys.stdin.read() if d == "-" else open(d).read() for d in a.diff]
    cwd = os.path.abspath(a.cwd or os.getcwd())
    remote, branch = pr["remote"], pr["branch"]
    on = branch_of(repo)
    if on != branch:
        raise Fail(f"the checkout is on {on or 'no branch'}, not the fog's branch {branch}: check it out and finish again")
    head = repo.g("rev-parse", "HEAD").stdout.strip()
    # The empty commit made at `start` gives way to the fog's commit. If
    # someone pushed to the branch since, `sync` brought HEAD up to it, and
    # the commit goes on theirs.
    parent = pr["base_commit"] if pr.get("empty") and head == pr["empty"] else head
    top = os.path.realpath(repo.top)
    draft = os.path.realpath(pr["draft"])
    taken, skipped, fuzzy = {}, {}, ""
    with tempfile.TemporaryDirectory() as tmp:
        env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
        repo.git("read-tree", parent, env=env)
        # Each diff goes on after the one before it (a second fog, for the
        # fixes made after the first cleared).
        for n, diff in enumerate(diffs, 1):
            patch = []
            for old, new, hunks in files_of(diff):
                name = new[2:] if new.startswith("b/") else new
                path = os.path.realpath(name if os.path.isabs(name) else os.path.join(cwd, name))
                rel = os.path.relpath(path, top)
                if (path == draft or rel.startswith("..") or any(path == d or path.startswith(d + os.sep) for d in repo.gitdirs)
                        or not os.path.isfile(path)):
                    skipped[name] = True
                    continue
                exists = repo.git("cat-file", "-e", f":{rel}", env=env, check=False).returncode == 0
                patch.append(f"--- {'a/' + rel if exists else '/dev/null'}\n+++ b/{rel}\n")
                patch.extend(hunks)
                taken[rel] = True
            if not patch:
                continue
            with open(os.path.join(tmp, "fog.patch"), "w") as f:
                f.write("".join(patch))
            # A fog's diff is against the working tree when the fog came,
            # which may have had changes of its own near the fog's (work not
            # committed yet): then its context does not match the branch,
            # and a hunk goes on with one line of context, as `patch` tries
            # with less context.
            for context in ([], ["-C1"]):
                p = repo.git("apply", "--cached", *context, os.path.join(tmp, "fog.patch"), env=env, check=False)
                if p.returncode == 0:
                    break
                fuzzy = " (with less context: the working tree had changes of its own in these files before the fog; look at the commit)"
            else:
                which = f" {n}" if len(diffs) > 1 else ""
                raise Fail(f"the fog's diff{which} does not go onto the branch (nothing was committed; the files may have changed "
                           f"before the fog in the working tree, or the base moved):\n{p.stderr.strip()}")
        if not taken:
            raise Fail("nothing to commit: no file of the working tree in the diff" + (f" (left out: {', '.join(skipped)})" if skipped else ""))
        tree = repo.git("write-tree", env=env).stdout.strip()
        if tree == repo.git("rev-parse", f"{parent}^{{tree}}").stdout.strip():
            raise Fail("nothing to commit: the branch has these changes already")
        message = a.message or a.title or pr["title"]
        commit = repo.git("commit-tree", tree, "-p", parent, "-F", "-", input=message + "\n").stdout.strip()
    p = push(repo, remote, branch, commit, lease=head if parent != head else None)
    if p.returncode != 0:
        raise Fail(f"could not push to {branch}, nothing was committed (if someone pushed to it, finish again: it goes on "
                   f"theirs): {(p.stderr or p.stdout).strip()}")
    # HEAD and the index to the commit; the working tree has it already,
    # and keeps what it had before the fog as a change.
    repo.g("update-ref", "HEAD", commit, head)
    repo.g("reset", "-q", "HEAD", "--", *taken)
    track(repo, remote, branch)
    os.remove(repo.state)
    noted = ""
    try:
        note(repo, pr)
    except Fail as e:
        noted = f"\nThe description was not put on the pull request ({e}); it is in {pr['draft']}."
    if a.title:
        p = run(["gh", "pr", "edit", pr["url"], "--title", a.title], repo.top, check=False)
        if p.returncode != 0:
            noted += f"\nThe title was not changed: {(p.stderr or p.stdout).strip()}"
    print(f"committed {commit[:9]} on {branch} ({len(taken)} file(s): {', '.join(taken)}) and pushed it{fuzzy}; HEAD is on it.")
    if skipped:
        print(f"Left out (not files of the working tree): {', '.join(skipped)}.")
    print(f"The pull request stays a draft: {pr['url']}{noted}")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("start", help="the checkout's branch and its draft pull request")
    s.add_argument("--title", help="default: deep fog <date>; the fog's pull request gets its title at finish")
    s.add_argument("--branch", help="the new branch, when on the default branch (default: fog/<date>-<time>, or fog_branch "
                   "of .kiri/git.json)")
    s.add_argument("--base", help="the branch to merge into (default: the remote's default branch)")
    sub.add_parser("show", help="the fog's pull request and draft file")
    sub.add_parser("note", help="put the draft on the pull request")
    f = sub.add_parser("finish", help="commit the fog's diff on the branch and push it")
    f.add_argument("--diff", required=True, action="append",
                   help="the fog's diff (- for stdin); again for a later fog's, which goes on after it")
    f.add_argument("-m", "--message", help="the commit message (default: the title)")
    f.add_argument("--title", help="the pull request's title now, for all that went in")
    f.add_argument("--cwd", help="the directory the diff's names are relative to: kiri's (default: this one)")
    sub.add_parser("drop", help="forget the fog's pull request")
    sub.add_parser("rules", help="the repository's rules for branches and pull requests (.kiri/git.json)")
    y = sub.add_parser("sync", help="put the checkout where it belongs, keeping the working tree's changes")
    y.add_argument("--log", action="store_true", help="say it in <git dir>/kiri/sync.log (for the SessionStart hook)")
    a = ap.parse_args(argv)
    try:
        repo = Repo(os.getcwd())
        if a.cmd == "start":
            start(repo, a)
        elif a.cmd == "show":
            print(describe(need(repo)))
        elif a.cmd == "note":
            pr = need(repo)
            note(repo, pr)
            print(f"put {pr['draft']} on {pr['url']}")
        elif a.cmd == "finish":
            finish(repo, need(repo), a)
        elif a.cmd == "rules":
            rules(repo)
        elif a.cmd == "drop":
            need(repo)
            os.remove(repo.state)
            print("forgot the fog's pull request (it and the branch stay)")
        elif a.cmd == "sync":
            try:
                said = sync(repo)[1]
            except (Fail, OSError) as e:
                said = f"failed: {e}"
            if a.log:
                sync_log(repo, said)
            else:
                print(said)
    except Fail as e:
        print(f"kiri_fog_pr: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
