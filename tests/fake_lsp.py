#!/usr/bin/env python3
"""A language server for kiri's tests (#143, src/builtin/lsp.rs).

It keeps the documents kiri gives it (whole texts) and answers from them:

- diagnostics: an error where a line has `BROKEN`, a warning at `ODD`,
  sent after each didOpen, didChange and didSave
- definition: where `fn {word}` names the word at the place (one Location)
- typeDefinition: `type {word}` (LocationLinks)
- implementation: every `impl {word}` (Locations)
- references: every whole `{word}`
- hover: a code block naming the word, and a long line
- rename: every whole `{word}` in the documents and in the `.rs` files of
  the root on disk that kiri has not given it
- codeAction: a fix of `BROKEN` (only when kiri gives that diagnostic in the
  context), a command (`workspace/executeCommand` has the server ask kiri
  to put `// note` at the top, by `workspace/applyEdit`), one to be filled
  in (`codeAction/resolve` puts `// resolved` at the top), a disabled one
- documentSymbol: `fn`, `type` and `impl` lines, the indented ones as
  children of the `impl` above them

The columns are in the encoding it picked: `--enc` forces one, else UTF-8
if kiri offers it. After `initialized` it asks kiri a request of its own
(`workspace/configuration`) and some progress. `--log FILE` writes what
came, a line each: the method, or `answer {result}` for kiri's answers.
"""

import json
import os
import re
import sys
import urllib.parse

args = sys.argv[1:]
log = open(args[args.index("--log") + 1], "a") if "--log" in args else None
force = args[args.index("--enc") + 1] if "--enc" in args else None
docs = {}
enc = "utf-16"
root = None


def note(s):
    if log:
        log.write(s + "\n")
        log.flush()


def read():
    n = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            if n is not None:
                break
            continue
        k, _, v = line.partition(b":")
        if k.strip().lower() == b"content-length":
            n = int(v)
    return json.loads(sys.stdin.buffer.read(n))


def send(m):
    b = json.dumps(m).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(b) + b)
    sys.stdout.buffer.flush()


def units(s):
    if enc == "utf-8":
        return len(s.encode())
    if enc == "utf-16":
        return len(s.encode("utf-16-le")) // 2
    return len(s)


def char_at(line, u):
    n = 0
    for i, c in enumerate(line):
        n += units(c)
        if n > u:
            return i
    return len(line)


def place(uri, n, u):
    return {"start": {"line": n, "character": u}, "end": {"line": n, "character": u}}


def diagnose(uri):
    out = []
    for i, l in enumerate(docs.get(uri, "").split("\n")):
        for word, sev, msg in (("BROKEN", 1, "broken here\nsecond line"), ("ODD", 2, "odd")):
            j = l.find(word)
            if j >= 0:
                out.append({"range": place(uri, i, units(l[:j])), "severity": sev, "source": "fake", "message": msg})
    send({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": out}})


def word(p):
    lines = docs[p["textDocument"]["uri"]].split("\n")
    line = lines[p["position"]["line"]]
    i = char_at(line, p["position"]["character"])
    for m in re.finditer(r"\w+", line):
        if m.start() <= i < m.end():
            return m.group()
    return None


def find(pattern):
    out = []
    for uri, text in docs.items():
        for n, l in enumerate(text.split("\n")):
            for m in re.finditer(pattern, l):
                out.append((uri, n, units(l[: m.start()])))
    return out


def edits_of(text, pattern, new):
    out = []
    for n, l in enumerate(text.split("\n")):
        for m in re.finditer(pattern, l):
            out.append({"range": {"start": {"line": n, "character": units(l[: m.start()])}, "end": {"line": n, "character": units(l[: m.end()])}}, "newText": new})
    return out


def rename(p):
    w = word(p)
    pattern = r"\b%s\b" % re.escape(w)
    changes = {u: edits_of(t, pattern, p["newName"]) for u, t in docs.items()}
    for f in sorted(os.listdir(root)):
        uri = "file://" + urllib.parse.quote(os.path.join(root, f))
        if f.endswith(".rs") and uri not in docs:
            changes[uri] = edits_of(open(os.path.join(root, f)).read(), pattern, p["newName"])
    return {"changes": {u: e for u, e in changes.items() if e}}


def top(uri, text):
    return {"changes": {uri: [{"range": place(uri, 0, 0), "newText": text}]}}


def actions(p):
    uri = p["textDocument"]["uri"]
    r = p["range"]
    note("range %d-%d" % (r["start"]["line"], r["end"]["line"]))
    out = []
    for d in p["context"]["diagnostics"]:
        if d["message"].startswith("broken"):
            n, c = d["range"]["start"]["line"], d["range"]["start"]["character"]
            fix = {"range": {"start": {"line": n, "character": c}, "end": {"line": n, "character": c + units("BROKEN")}}, "newText": "FIXED"}
            out.append({"title": "Fix BROKEN", "kind": "quickfix", "edit": {"documentChanges": [{"textDocument": {"uri": uri, "version": None}, "edits": [fix]}]}})
    out.append({"title": "Add a note", "command": "fake.note", "arguments": [uri]})
    out.append({"title": "Resolve me", "kind": "refactor", "data": {"uri": uri}})
    out.append({"title": "Disabled", "disabled": {"reason": "not now"}})
    return out


def symbols(uri):
    out = []
    for n, l in enumerate(docs[uri].split("\n")):
        m = re.match(r"(\s*)(fn|type|impl) (\w+)", l)
        if not m:
            continue
        kind = {"fn": 12, "type": 26, "impl": 23}[m.group(2)]
        c = units(l[: m.start(3)])
        s = {"name": m.group(3), "kind": kind, "range": place(uri, n, 0), "selectionRange": place(uri, n, c), "children": []}
        if m.group(1) and out:
            out[-1]["children"].append(s)
        else:
            out.append(s)
    return out


def answer(method, p):
    if method == "textDocument/codeAction":
        return actions(p)
    if method == "textDocument/documentSymbol":
        return symbols(p["textDocument"]["uri"])
    w = word(p)
    if w is None:
        return None
    if method == "textDocument/hover":
        long = "The word `%s`, which this server knows about only what its documents say, %s." % (w, "and that is all " * 4)
        return {"contents": {"kind": "markdown", "value": "```rust\nfn %s\n```\n\n---\n\n%s" % (w, long)}}
    if method == "textDocument/rename":
        return rename(p)
    w = re.escape(w)
    if method == "textDocument/definition":
        r = [{"uri": u, "range": place(u, n, c)} for u, n, c in find(r"(?<=fn )%s\b" % w)]
        return r[0] if r else None
    if method == "textDocument/typeDefinition":
        return [{"targetUri": u, "targetRange": place(u, n, 0), "targetSelectionRange": place(u, n, c)} for u, n, c in find(r"(?<=type )%s\b" % w)]
    if method == "textDocument/implementation":
        return [{"uri": u, "range": place(u, n, c)} for u, n, c in find(r"(?<=impl )%s\b" % w)]
    return [{"uri": u, "range": place(u, n, c)} for u, n, c in find(r"\b%s\b" % w)]


while True:
    m = read()
    if m is None:
        break
    method = m.get("method")
    if method is None:
        note("answer %s" % json.dumps(m.get("result")))
        continue
    note(method)
    p = m.get("params") or {}
    if method == "initialize":
        offered = p["capabilities"].get("general", {}).get("positionEncodings", [])
        enc = force or ("utf-8" if "utf-8" in offered else "utf-16")
        root = urllib.parse.unquote(p["rootUri"][len("file://"):])
        caps = {"positionEncoding": enc, "textDocumentSync": {"openClose": True, "change": 1, "save": True}}
        send({"jsonrpc": "2.0", "id": m["id"], "result": {"capabilities": caps, "serverInfo": {"name": "fake"}}})
    elif method == "initialized":
        send({"jsonrpc": "2.0", "id": "cfg", "method": "workspace/configuration", "params": {"items": [{"section": "fake"}]}})
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": 1, "value": {"kind": "begin", "title": "reading"}}})
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": 1, "value": {"kind": "end"}}})
    elif method == "textDocument/didOpen":
        d = p["textDocument"]
        docs[d["uri"]] = d["text"]
        diagnose(d["uri"])
    elif method == "textDocument/didChange":
        uri = p["textDocument"]["uri"]
        docs[uri] = p["contentChanges"][-1]["text"]
        diagnose(uri)
    elif method == "textDocument/didSave":
        diagnose(p["textDocument"]["uri"])
    elif method == "textDocument/didClose":
        docs.pop(p["textDocument"]["uri"], None)
    elif method.startswith("textDocument/"):
        send({"jsonrpc": "2.0", "id": m["id"], "result": answer(method, p)})
    elif method == "workspace/executeCommand":
        send({"jsonrpc": "2.0", "id": "apply", "method": "workspace/applyEdit", "params": {"edit": top(p["arguments"][0], "// note\n")}})
        send({"jsonrpc": "2.0", "id": m["id"], "result": None})
    elif method == "codeAction/resolve":
        send({"jsonrpc": "2.0", "id": m["id"], "result": dict(p, edit=top(p["data"]["uri"], "// resolved\n"))})
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": m["id"], "result": None})
    elif method == "exit":
        break
