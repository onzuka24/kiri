// The editor in the browser (#159): CodeMirror 6 on the hub's one true copy
// of the buffer (KiriHub.Doc, #158), kept in step by @codemirror/collab.
//
// What is typed goes to the hub once the typing has paused for half a
// second, as one push: one undo step in kiri. kiri's own changes (agents,
// the person at kiri's screen) come back as updates; what was typed and not
// yet taken is rebased on them and sent again. Cmd-Z and Shift-Cmd-Z are
// kiri's undo and redo (the newest change first, whoever made it, as `u`
// in kiri), not CodeMirror's; Cmd-S is kiri's save. The page's LiveView
// (KiriHubWeb.EditLive) passes everything on. The page's own fog (fog.js)
// is turned by the buttons in the bar above the editor.
//
// window.js makes the LiveSocket and takes the hooks of window.kiriHooks.
import { ChangeSet, Compartment, EditorState } from "@codemirror/state";
import {
  EditorView, drawSelection, highlightActiveLine, highlightActiveLineGutter, highlightSpecialChars, keymap, lineNumbers,
} from "@codemirror/view";
import { defaultKeymap, indentWithTab } from "@codemirror/commands";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { collab, getSyncedVersion, receiveUpdates, sendableUpdates } from "@codemirror/collab";
import { fogExtension, loadFogs, remote, saveFogs, setFogs, setMarks } from "./fog.js";
import { recentExtension } from "./recent.js";

const QUIET = 500;    // ms of no typing before what was typed is sent
const RETRY = 1000;   // ms before sending again what kiri refused

const editable = (on) => [EditorState.readOnly.of(!on), EditorView.editable.of(on)];

const theme = EditorView.theme({
  "&": { color: "#c8ccd4", backgroundColor: "#15181d", height: "100%" },
  ".cm-scroller": { fontFamily: "ui-monospace, Menlo, monospace", fontSize: "13px", lineHeight: "1.45" },
  ".cm-content": { caretColor: "#e6e9ef" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "#e6e9ef" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: "#3a4250" },
  ".cm-activeLine": { backgroundColor: "#1d2128" },
  ".cm-gutters": { backgroundColor: "#15181d", color: "#5c6370", border: "none" },
  ".cm-activeLineGutter": { backgroundColor: "#1d2128", color: "#9aa3b2" },
  ".cm-panels": { backgroundColor: "#1d2128", color: "#c8ccd4" },
  ".cm-searchMatch": { backgroundColor: "#4b5263" },
  ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: "#6b5b2e" },
  ".cm-selectionMatch": { backgroundColor: "#2c313a" },
}, { dark: true });

const Editor = {
  mounted() {
    this.waiting = [];
    this.fogs = loadFogs();
    this.bar = document.createElement("div");
    this.bar.className = "editbar";
    this.bar.append("this page: ");
    for (const [key, label, title] of [
      ["fog", "fog", "fog over the lines further than 5 from the cursor"],
      ["war", "fog of war", "fog over the lines not seen on this page (a line someone else changes is not seen again)"],
      ["marks", "fog marks", "in a deep fog, mark the lines changed since it came"],
    ]) {
      const b = document.createElement("button");
      b.className = "switch" + (this.fogs[key] ? " on" : "");
      b.textContent = label;
      b.title = title;
      b.addEventListener("click", () => {
        this.fogs = Object.assign({}, this.fogs, { [key]: !this.fogs[key] });
        b.classList.toggle("on", this.fogs[key]);
        saveFogs(this.fogs);
        if (this.view) this.view.dispatch({ effects: setFogs.of(this.fogs) });
      });
      this.bar.append(b, " ");
    }
    this.status = document.createElement("span");
    this.status.className = "editsay";
    this.bar.append(this.status);
    this.host = document.createElement("div");
    this.host.className = "edithost";
    this.el.replaceChildren(this.bar, this.host);
    this.say("opening…");
    // In a panel of the desk (#192) the events are named for the panel:
    // what is pushed goes to every hook of the page.
    const ev = (name) => name + (this.el.dataset.events || "");
    this.handleEvent(ev("updates"), (m) => this.receive(m));
    this.handleEvent(ev("gone"), (m) => this.close(m.why || "the document is closed: reload the page"));
    this.handleEvent(ev("fogmarks"), (m) => this.view && this.view.dispatch({ effects: setMarks.of(m.lines) }));
    this.pushEvent("doc", {}, (r) => this.open(r));
  },

  destroyed() {
    clearTimeout(this.timer);
    clearTimeout(this.retry);
    if (this.view) this.view.destroy();
  },

  open(r) {
    if (r.error) return this.close(r.error);
    const writable = !!r.writable;
    this.mode = new Compartment();
    const later = (what) => () => (this.later(() => this.ask(what)), true);
    this.view = new EditorView({
      parent: this.host,
      state: EditorState.create({
        doc: r.text,
        extensions: [
          lineNumbers(), highlightActiveLineGutter(), highlightSpecialChars(), drawSelection(), highlightActiveLine(),
          highlightSelectionMatches(), search({ top: true }),
          keymap.of([
            { key: "Mod-s", run: later("save"), preventDefault: true },
            { key: "Mod-z", run: later("undo"), preventDefault: true },
            { key: "Mod-Shift-z", run: later("redo"), preventDefault: true },
            { key: "Mod-y", run: later("redo"), preventDefault: true },
            ...searchKeymap, ...defaultKeymap, indentWithTab,
          ]),
          collab({ startVersion: r.version }),
          this.mode.of(editable(writable)),
          fogExtension,
          recentExtension,
          EditorView.updateListener.of((u) => { if (u.docChanged && this.unsent()) this.schedule(); }),
          theme,
        ],
      }),
    });
    this.view.dispatch({ effects: [setFogs.of(this.fogs), setMarks.of(r.fog_lines || [])] });
    this.say(writable ? "" : "read only");
    // Opened from a line of a diff (#160): the cursor there, in the middle.
    const at = parseInt(this.el.dataset.line || "", 10);
    if (at >= 1) {
      const pos = this.view.state.doc.line(Math.min(at, this.view.state.doc.lines)).from;
      this.view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: "center" }) });
    }
    // In a panel of the desk (#192), not: the person is elsewhere.
    if (!this.el.dataset.embed) this.view.focus();
  },

  unsent() { return this.view && sendableUpdates(this.view.state).length > 0; },

  schedule() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.push(), QUIET);
  },

  // What was typed and not yet taken, as one push: the updates as they are
  // (the hub keeps them for everyone), and their changes composed into one
  // (what goes to kiri, as one undo step).
  push() {
    clearTimeout(this.timer);
    clearTimeout(this.retry);
    if (this.pushing || this.closed || !this.view) return;
    const ups = sendableUpdates(this.view.state);
    if (!ups.length) return this.flush();
    let changes = ups[0].changes;
    for (const u of ups.slice(1)) changes = changes.compose(u.changes);
    this.pushing = true;
    this.pushEvent("push", {
      version: getSyncedVersion(this.view.state),
      updates: ups.map((u) => ({ clientID: u.clientID, changes: u.changes.toJSON() })),
      changes: changes.toJSON(),
    }, (r) => {
      this.pushing = false;
      if (r.ok) return r.error && this.say(r.error);  // they come back as updates (a memo's save may fail, #199)
      if (r.stale) {                    // kiri changed first: its updates come, then again
        this.retry = setTimeout(() => this.push(), RETRY);
        return;
      }
      this.say(r.error || "not taken");
    });
  },

  // Updates from version `from` on: kiri's, other pages', and this page's
  // own (which confirms them). Those already had are skipped.
  receive({ from, updates }) {
    if (!this.view || this.closed) return;
    const at = getSyncedVersion(this.view.state);
    if (from > at) return this.close("out of step with the hub: reload the page");
    const fresh = updates.slice(at - from);
    if (!fresh.length) return;
    this.view.dispatch(receiveUpdates(this.view.state,
      fresh.map((u) => ({ changes: ChangeSet.fromJSON(u.changes), clientID: u.clientID }))),
    { annotations: remote.of(true) });
    if (!this.unsent()) return this.flush();
    if (this.waiting.length) this.push(); else this.schedule();
  },

  // Runs `fn` once all that was typed is in kiri (save, undo, redo).
  later(fn) {
    this.waiting.push(fn);
    this.push();
  },

  flush() {
    if (this.pushing || this.unsent()) return;
    const fns = this.waiting;
    this.waiting = [];
    fns.forEach((fn) => fn());
  },

  ask(what) {
    this.pushEvent(what, {}, (r) => this.say(r.error || (what === "save" ? "saved" : "")));
  },

  say(text) { this.status.textContent = text; },

  close(why) {
    this.say(why);
    this.closed = true;
    if (this.view) this.view.dispatch({ effects: this.mode.reconfigure(editable(false)) });
  },
};

window.kiriHooks = Object.assign(window.kiriHooks || {}, { Editor });
