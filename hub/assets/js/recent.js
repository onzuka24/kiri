// The lines someone else changed lately (#160): kiri's updates (an agent,
// the person at kiri's screen) and other pages', lit and fading over FADE,
// as on the fog page's panels (#173). What this page types is not lit.
import { RangeSetBuilder, StateEffect, StateField } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin } from "@codemirror/view";
import { remote } from "./fog.js";

export const FADE = 30000;   // ms until a changed line is plain again
const STEPS = 6;              // how many shades it fades through
const tick = StateEffect.define();

// When each line (index: line number - 1) was last changed by someone
// else (ms since the epoch), or 0.
const changed = StateField.define({
  create: (state) => new Array(state.doc.lines).fill(0),
  update(v, tr) {
    return tr.docChanged ? mapTimes(v, tr, tr.annotation(remote) ? Date.now() : 0) : v;
  },
});

// `times` through the transaction's changes: the lines a change makes get
// `stamp`, the others keep theirs (as fog.js's mapSeen).
export function mapTimes(times, tr, stamp) {
  const old = tr.startState.doc, now = tr.state.doc;
  const out = [];
  let a = 1;   // the next old line to copy
  tr.changes.iterChanges((fromA, toA, fromB, toB) => {
    const la = old.lineAt(fromA).number, lb = old.lineAt(toA).number;
    const na = now.lineAt(fromB).number, nb = now.lineAt(toB).number;
    while (a < la) out.push(times[a++ - 1] || 0);
    out.length = Math.min(out.length, na - 1);
    while (out.length < na - 1) out.push(0);
    for (let l = na; l <= nb; l++) out.push(stamp);
    a = Math.max(a, lb + 1);
  });
  while (a <= old.lines) out.push(times[a++ - 1] || 0);
  out.length = now.lines;
  for (let i = 0; i < out.length; i++) if (out[i] === undefined) out[i] = 0;
  return out;
}

const shades = [];
for (let i = 0; i < STEPS; i++) shades.push(Decoration.line({ class: "cm-recent cm-recent-" + i }));

const draw = ViewPlugin.fromClass(class {
  constructor(view) {
    this.view = view;
    this.decorations = this.build(view);
    this.timer = setInterval(() => this.age(), FADE / STEPS);
  }

  update(u) {
    const ticked = u.transactions.some((t) => t.effects.some((e) => e.is(tick)));
    if (u.docChanged || u.viewportChanged || ticked) this.decorations = this.build(u.view);
  }

  destroy() { clearInterval(this.timer); }

  // A new shade while some line is still lit.
  age() {
    const now = Date.now();
    if (this.view.state.field(changed).some((t) => t && now - t < FADE + FADE / STEPS)) {
      this.view.dispatch({ effects: tick.of(null) });
    }
  }

  build(view) {
    const b = new RangeSetBuilder();
    const times = view.state.field(changed), doc = view.state.doc, now = Date.now();
    let last = 0;
    for (const { from, to } of view.visibleRanges) {
      for (let pos = from; pos <= to;) {
        const line = doc.lineAt(pos);
        if (line.number > last) {
          last = line.number;
          const t = times[line.number - 1];
          if (t && now - t < FADE) b.add(line.from, line.from, shades[Math.floor((now - t) / (FADE / STEPS))]);
        }
        pos = line.to + 1;
      }
    }
    return b.finish();
  }
}, { decorations: (v) => v.decorations });

const style = EditorView.theme(Object.fromEntries(
  Array.from({ length: STEPS }, (_, i) => [
    ".cm-line.cm-recent-" + i, { backgroundColor: `rgba(108, 182, 217, ${(0.32 * (STEPS - i)) / STEPS})` },
  ]),
));

export const recentExtension = [changed, draw, style];
