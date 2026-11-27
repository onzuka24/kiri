// The fog drawn in the browser's editor (#159): the page's own, turned on
// and off by the page's buttons and kept in this browser. Nothing of it
// goes to kiri (kiri's own fog is turned by the switches at the top).
//
// - fog: the lines further than FOCUS from the cursor, as kiri's :Fog
//   with 'fogfocus' 5
// - fog of war: the lines not seen on this page yet, as kiri's :FogOfWar.
//   What the person scrolls to, clicks or types is seen; a line someone
//   else changes (kiri's updates) is not seen again
// - marks: in a deep fog, the lines changed since it came (the hub reads
//   them from kiri's diff of the file)
import { Annotation, RangeSetBuilder, StateEffect, StateField } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin } from "@codemirror/view";

export const FOCUS = 5;

// On a transaction of someone else's changes (the updates from the hub).
export const remote = Annotation.define();
// The page's switches: { fog, war, marks }.
export const setFogs = StateEffect.define();
// The deep fog's changed lines, from 0.
export const setMarks = StateEffect.define();
const sawLines = StateEffect.define();

const KEY = "kiri-page-fogs";

export function loadFogs() {
  const off = { fog: false, war: false, marks: true };
  try {
    return Object.assign(off, JSON.parse(window.localStorage.getItem(KEY) || "{}"));
  } catch (e) {
    return off;
  }
}

export function saveFogs(fogs) {
  try { window.localStorage.setItem(KEY, JSON.stringify(fogs)); } catch (e) { /* not kept */ }
}

const fogs = StateField.define({
  create: () => ({ fog: false, war: false, marks: true }),
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setFogs)) v = e.value;
    return v;
  },
});

const marks = StateField.define({
  create: () => new Set(),
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setMarks)) v = new Set(e.value);
    return v;
  },
});

// Whether each line (index: line number - 1) was seen on this page. The
// lines a change makes are seen when the person made it, not when someone
// else did; the others keep what they had.
const seen = StateField.define({
  create: (state) => new Array(state.doc.lines).fill(false),
  update(v, tr) {
    if (tr.docChanged) v = mapSeen(v, tr, !!tr.annotation(remote));
    for (const e of tr.effects) {
      if (!e.is(sawLines)) continue;
      v = v.slice();
      for (let l = e.value[0]; l <= e.value[1] && l <= v.length; l++) v[l - 1] = true;
    }
    return v;
  },
});

export function mapSeen(seen, tr, byOthers) {
  const old = tr.startState.doc, now = tr.state.doc;
  const out = [];
  let a = 1;   // the next old line to copy
  tr.changes.iterChanges((fromA, toA, fromB, toB) => {
    const la = old.lineAt(fromA).number, lb = old.lineAt(toA).number;
    const na = now.lineAt(fromB).number, nb = now.lineAt(toB).number;
    while (a < la) out.push(!!seen[a++ - 1]);
    out.length = Math.min(out.length, na - 1);
    while (out.length < na - 1) out.push(false);
    for (let l = na; l <= nb; l++) out.push(!byOthers);
    a = Math.max(a, lb + 1);
  });
  while (a <= old.lines) out.push(!!seen[a++ - 1]);
  out.length = now.lines;
  for (let i = 0; i < out.length; i++) if (out[i] === undefined) out[i] = false;
  return out;
}

const classes = {};
const lineDeco = (cls) => (classes[cls] ||= Decoration.line({ class: cls }));

const draw = ViewPlugin.fromClass(class {
  constructor(view) {
    this.view = view;
    this.decorations = this.build(view);
    this.onScroll = () => this.look();
    view.scrollDOM.addEventListener("scroll", this.onScroll, { passive: true });
    setTimeout(() => this.look(), 0);
  }

  update(u) {
    this.decorations = this.build(u.view);
    // What the person looks at is seen: a scroll, a click, typing. Not
    // someone else's change, which may also move what is shown.
    const mine = u.transactions.length > 0 && u.transactions.every((t) => !t.annotation(remote));
    if (mine && (u.docChanged || u.selectionSet)) setTimeout(() => this.look(), 0);
  }

  destroy() {
    this.view.scrollDOM.removeEventListener("scroll", this.onScroll);
    this.gone = true;
  }

  // The lines on the screen now become seen.
  look() {
    const view = this.view;
    if (this.gone || document.visibilityState !== "visible") return;
    const top = view.scrollDOM.scrollTop, height = view.scrollDOM.clientHeight;
    const doc = view.state.doc;
    const a = doc.lineAt(view.lineBlockAtHeight(top).from).number;
    const b = doc.lineAt(view.lineBlockAtHeight(top + height).to).number;
    const s = view.state.field(seen);
    for (let l = a; l <= b; l++) {
      if (!s[l - 1]) {
        view.dispatch({ effects: sawLines.of([a, b]) });
        return;
      }
    }
  }

  build(view) {
    const f = view.state.field(fogs), m = view.state.field(marks), s = view.state.field(seen);
    const b = new RangeSetBuilder();
    if (!f.fog && !f.war && !(f.marks && m.size)) return b.finish();
    const doc = view.state.doc;
    const cur = doc.lineAt(view.state.selection.main.head).number;
    let last = 0;
    for (const { from, to } of view.visibleRanges) {
      for (let pos = from; pos <= to;) {
        const line = doc.lineAt(pos);
        if (line.number > last) {
          last = line.number;
          const n = line.number;
          const foggy = (f.fog && Math.abs(n - cur) > FOCUS) || (f.war && !s[n - 1]);
          const marked = f.marks && m.has(n - 1);
          const cls = [foggy && "cm-fog", marked && "cm-fogmark"].filter(Boolean).join(" ");
          if (cls) b.add(line.from, line.from, lineDeco(cls));
        }
        pos = line.to + 1;
      }
    }
    return b.finish();
  }
}, { decorations: (v) => v.decorations });

const style = EditorView.theme({
  ".cm-line.cm-fog": { opacity: "0.28" },
  ".cm-line.cm-fogmark": { boxShadow: "inset 3px 0 #8a93a6", backgroundColor: "#1f232b" },
});

export const fogExtension = [fogs, marks, seen, draw, style];
