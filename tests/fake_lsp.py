#!/usr/bin/env python3
"""A language server for kiri's tests (#143, src/builtin/lsp.rs).

It keeps the documents kiri gives it (whole texts) and answers from them:

- diagnostics: an error where a line has `BROKEN`, a warning at `ODD`,
  sent after each didOpen, didChange and didSave
- definition: where `fn {word}` names the word at the place (one Location)
- typeDefinition: `type {word}` (LocationLinks)
- implementation: every `impl {word}` (Locations)
- references: every whole `{word}`

The columns are in the encoding it picked: `--enc` forces one, else UTF-8
if kiri offers it. After `initialized` it asks kiri a request of its own
(`workspace/configuration`) and some progress. `--log FILE` writes what
came, a line each: the method, or `answer {result}` for kiri's answers.
"""

import json
import re
import sys

args = sys.argv[1:]
log = open(args[args.index("--log") + 1], "a") if "--log" in args else None
force = args[args.index("--enc") + 1] if "--enc" in args else None
docs = {}
enc = "utf-16"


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


def answer(method, p):
    w = word(p)
    if w is None:
        return None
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
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": m["id"], "result": None})
    elif method == "exit":
        break
