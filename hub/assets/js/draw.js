// A drawing's panel of the desk (#265): to tell an AI with a picture, as a
// person draws on a whiteboard. Lines by hand, boxes, ellipses, arrows (one
// way or both) and text, moved and taken away again; undone and done again.
// A line by hand is drawn by dragging with ✎, or with any tool by moving
// the pointer while Control is held (no click: easy on a trackpad). T puts
// a text's input where the pointer is, and so does a double-click (on a
// text: the text changed).
//
// A picture may lie under the drawing, to draw on (a screenshot to mark):
// pasted (⌘V), dropped on the panel or picked with `base`, and taken away
// with `base ×` (the shapes stay). The drawing then takes the picture's
// shape (W wide, as high as the picture makes it), the picture is made at
// most BASE_MAX pixels wide and the hub keeps it beside the shapes
// (`sketch_base`: `<date>-<time>.base.png`, or `.jpg` for a large photo).
// Putting it or taking it away is undone like any change.
//
// The shapes are kept in the canvas's own units (W × H, from the top left),
// whatever the panel's size, and go to the hub as they change (`sketch_save`:
// `.kiri/sketch/<date>-<time>.json`), so that the page loaded again finds
// them (`sketch_load`). `save` (⌘S) has the hub write the picture beside
// the shapes (`sketch_png`); `copy` puts on the clipboard the picture (W × H, on
// white: Ctrl-V in Claude Code) and its shapes as text (⌘V: what is in which
// box and what an arrow joins, which the AI then need not read from the
// picture), and has the hub write the picture beside the shapes
// (`sketch_png`).
//
// No package: a canvas and the pointer's events.

const W = 1600, H = 1000;
const FONT = 'system-ui, -apple-system, "Hiragino Sans", "Hiragino Kaku Gothic ProN", sans-serif';
const COLORS = [["#1a1a1f", "black"], ["#d62929", "red"], ["#1f5cdb", "blue"], ["#1a8c42", "green"]];
const TOOLS = [
  ["pen", "✎", "a line by hand (P); with any tool, move the pointer holding Control", "p"],
  ["rect", "▭", "a box (R)", "r"],
  ["ellipse", "◯", "an ellipse (O)", "o"],
  ["arrow", "→", "an arrow (A)", "a"],
  ["both", "↔", "an arrow both ways (B)", "b"],
  ["text", "T", "text: click, type, Enter (with any tool: double-click, or the key T where the pointer is); double-click a text to change it", null],
  ["move", "✥", "move a shape, Delete takes it away (V)", "v"],
];
const LINE = 4;          // a shape's line
const TEXT = 34;         // text's size
const KEEP_AFTER = 600;  // ms of quiet before the shapes are sent
const DOT_AFTER = 400;   // ms a dot by hand waits: a double-click is not two dots
const BASE_MAX = 2400;   // the widest a picture under the drawing is kept
const BASE_PNG = 5500000; // bytes: a larger PNG is kept as a JPEG
const HIGH = [100, 8000]; // the drawing's height, at least and at most

const dist2 = (a, b) => (a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2;

// The distance from p to the segment a–b.
function toSegment(p, a, b) {
  const l = dist2(a, b);
  if (!l) return Math.sqrt(dist2(p, a));
  const t = Math.max(0, Math.min(1, ((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / l));
  return Math.sqrt(dist2(p, [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]));
}

const round = (n) => Math.round(n);

const Draw = {
  mounted() {
    this.id = this.el.dataset.id;
    this.shapes = [];
    this.undos = [];
    this.redos = [];
    this.tool = "pen";
    this.color = COLORS[0][0];
    this.selected = null;
    this.now = null;       // the shape being drawn
    this.files = null;     // {json, png}, relative to kiri's directory
    this.next = 1;
    this.H = H;            // the drawing's height (a picture under it changes it)
    this.base = null;      // the picture under it: {url, w, h, img, path}
    this.build();
    this.pushEvent("sketch_load", { id: this.id }, (r) => {
      if (r.error) return this.say(r.error);
      this.files = { json: r.json, png: r.png };
      this.shapes = Array.isArray(r.shapes) ? r.shapes : [];
      for (const s of this.shapes) this.next = Math.max(this.next, (parseInt(String(s.id).slice(1), 10) || 0) + 1);
      if (r.height > 0) this.H = Math.max(HIGH[0], Math.min(HIGH[1], Math.round(r.height)));
      if (r.base) {
        const img = new Image();
        this.base = { url: r.base, w: 0, h: 0, img, path: r.base_path };
        img.onload = () => { this.base.w = img.naturalWidth; this.base.h = img.naturalHeight; this.paint(); };
        img.src = r.base;
      }
      this.fit();
    });
  },

  destroyed() {
    this.observer && this.observer.disconnect();
    window.removeEventListener("keyup", this.keyup);
    window.removeEventListener("blur", this.keyup);
    this.keepDot();
    if (this.timer) { clearTimeout(this.timer); this.keep(); }
  },

  // The bar of tools and colours, and the canvas.
  build() {
    const el = this.el;
    el.tabIndex = 0;
    el.innerHTML = "";
    const bar = document.createElement("div");
    bar.className = "drawbar";
    this.buttons = {};
    for (const [tool, label, title] of TOOLS) {
      const b = this.button(bar, label, title, () => this.use(tool));
      this.buttons[tool] = b;
    }
    bar.append(this.gap());
    this.swatches = {};
    COLORS.forEach(([c, name], i) => {
      const b = this.button(bar, "", `${name} (${i + 1})`, () => this.paintWith(c));
      b.classList.add("swatch");
      b.style.background = c;
      this.swatches[c] = b;
    });
    bar.append(this.gap());
    this.button(bar, "↶", "undo (⌘Z)", () => this.undo());
    this.button(bar, "↷", "redo (⇧⌘Z)", () => this.redo());
    this.button(bar, "clear", "take every shape away", () => this.change(() => { this.shapes = []; }));
    bar.append(this.gap());
    this.button(bar, "base", "a picture under the drawing, to draw on (or paste one with ⌘V, or drop one here)", () => this.file.click());
    this.unbase = this.button(bar, "base ×", "the picture under the drawing taken away (the shapes stay)", () => this.setBase(null));
    this.file = document.createElement("input");
    this.file.type = "file";
    this.file.accept = "image/*";
    this.file.style.display = "none";
    this.file.addEventListener("change", () => {
      const f = this.file.files[0];
      this.file.value = "";
      if (f) this.takeBase(f);
    });
    bar.append(this.file);
    bar.append(this.gap());
    this.button(bar, "save", "the picture written to .kiri/sketch/, beside its shapes (⌘S)", () => this.save());
    const copy = this.button(bar, "copy", "the picture to the clipboard (Ctrl-V in Claude Code) with its shapes as text (⌘V), and the picture written to .kiri/sketch/", () => this.copy());
    copy.classList.add("copy");
    this.said = document.createElement("span");
    this.said.className = "drawsaid";
    bar.append(this.said);
    el.append(bar);

    this.area = document.createElement("div");
    this.area.className = "drawarea";
    this.canvas = document.createElement("canvas");
    this.area.append(this.canvas);
    el.append(this.area);
    this.ctx = this.canvas.getContext("2d");

    this.canvas.addEventListener("pointerdown", (ev) => this.down(ev));
    this.canvas.addEventListener("pointermove", (ev) => this.move(ev));
    this.canvas.addEventListener("pointerup", (ev) => this.up(ev));
    this.canvas.addEventListener("pointercancel", (ev) => this.up(ev));
    this.canvas.addEventListener("dblclick", (ev) => this.double(ev));
    // Control-click is the browser's menu on macOS: not here.
    this.canvas.addEventListener("contextmenu", (ev) => ev.preventDefault());
    this.canvas.addEventListener("pointerleave", () => { this.hover = null; this.endControl(); });
    // Control let go while the pointer stays: the line ends.
    this.keyup = (ev) => { if (ev.key === "Control") this.endControl(); };
    window.addEventListener("keyup", this.keyup);
    window.addEventListener("blur", this.keyup);
    el.addEventListener("keydown", (ev) => this.key(ev));
    // A picture pasted while the panel has the keys, or dropped on it.
    el.addEventListener("paste", (ev) => {
      if (ev.target !== this.el) return;
      const f = this.imageIn(ev.clipboardData);
      if (f) { ev.preventDefault(); this.takeBase(f); }
    });
    const files = (ev) => ev.dataTransfer && Array.from(ev.dataTransfer.types || []).includes("Files");
    this.area.addEventListener("dragover", (ev) => {
      if (!files(ev)) return;
      ev.preventDefault();
      this.area.classList.add("dropping");
    });
    this.area.addEventListener("dragleave", () => this.area.classList.remove("dropping"));
    this.area.addEventListener("drop", (ev) => {
      this.area.classList.remove("dropping");
      if (!files(ev)) return;
      ev.preventDefault();
      const f = this.imageIn(ev.dataTransfer);
      if (f) this.takeBase(f);
      else this.say("not a picture");
    });
    this.observer = new ResizeObserver(() => this.fit());
    this.observer.observe(this.area);
    this.use("pen");
    this.paintWith(this.color);
    this.showBase();
  },

  button(bar, label, title, fn) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = label;
    b.title = title;
    b.addEventListener("click", (ev) => { ev.preventDefault(); fn(); this.el.focus({ preventScroll: true }); });
    bar.append(b);
    return b;
  },

  gap() {
    const s = document.createElement("span");
    s.className = "drawgap";
    return s;
  },

  say(text) {
    this.said.textContent = text || "";
    clearTimeout(this.sayTimer);
    if (text) this.sayTimer = setTimeout(() => { this.said.textContent = ""; }, 6000);
  },

  use(tool) {
    this.closeText(true);
    this.tool = tool;
    if (tool !== "move") this.selected = null;
    for (const [t, b] of Object.entries(this.buttons)) b.classList.toggle("on", t === tool);
    this.canvas.style.cursor = tool === "move" ? "move" : tool === "text" ? "text" : "crosshair";
    this.paint();
  },

  paintWith(c) {
    this.color = c;
    for (const [k, b] of Object.entries(this.swatches)) b.classList.toggle("on", k === c);
    const s = this.find(this.selected);
    if (s) this.change(() => { s.c = c; });
  },

  // The canvas fills the area; the drawing (W × H) fits in it, in the middle.
  fit() {
    const w = this.area.clientWidth, h = this.area.clientHeight;
    if (!w || !h) return;
    const px = window.devicePixelRatio || 1;
    this.canvas.width = Math.round(w * px);
    this.canvas.height = Math.round(h * px);
    this.canvas.style.width = w + "px";
    this.canvas.style.height = h + "px";
    this.k = Math.min(w / W, h / this.H);
    this.ox = (w - W * this.k) / 2;
    this.oy = (h - this.H * this.k) / 2;
    this.px = px;
    this.fitted = this.H;
    this.paint();
  },

  at(ev) {
    const r = this.canvas.getBoundingClientRect();
    return [(ev.clientX - r.left - this.ox) / this.k, (ev.clientY - r.top - this.oy) / this.k];
  },

  find(id) { return id && this.shapes.find((s) => s.id === id); },

  // What undo goes back to: the shapes, and the picture under them (held,
  // not copied) with the height it gave.
  snap() {
    return { shapes: JSON.stringify(this.shapes), base: this.base, h: this.H };
  },

  restore(snap) {
    this.shapes = JSON.parse(snap.shapes);
    this.H = snap.h;
    if (snap.base !== this.base) {
      this.base = snap.base;
      this.sendBase();
    }
  },

  // A change kept for undo, painted and sent.
  change(fn) {
    this.undos.push(this.snap());
    if (this.undos.length > 200) this.undos.shift();
    this.redos = [];
    fn();
    this.changed();
  },

  changed() {
    if (this.selected && !this.find(this.selected)) this.selected = null;
    this.showBase();
    if (this.fitted !== this.H) this.fit();
    else this.paint();
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.keep(), KEEP_AFTER);
  },

  keep() {
    this.timer = null;
    const doc = { width: W, height: this.H, base: this.base ? this.base.path || null : null, shapes: this.shapes };
    this.pushEvent("sketch_save", { id: this.id, doc }, (r) => {
      if (r && r.error) this.say(r.error);
    });
  },

  undo() {
    this.closeText(false);
    if (!this.undos.length) return;
    this.redos.push(this.snap());
    this.restore(this.undos.pop());
    this.changed();
  },

  redo() {
    if (!this.redos.length) return;
    this.undos.push(this.snap());
    this.restore(this.redos.pop());
    this.changed();
  },

  // MARK: the picture under the drawing

  // The first picture of a paste or a drop.
  imageIn(data) {
    if (!data) return null;
    for (const f of Array.from(data.files || [])) if (/^image\//.test(f.type)) return f;
    for (const it of Array.from(data.items || [])) {
      if (it.kind === "file" && /^image\//.test(it.type)) return it.getAsFile();
    }
    return null;
  },

  // A picture (a file or a blob) put under the drawing: made at most
  // BASE_MAX wide, a PNG (a JPEG when the PNG would be too large).
  takeBase(blob) {
    this.closeText(true);
    createImageBitmap(blob)
      .then((bmp) => {
        const w = Math.min(BASE_MAX, bmp.width), h = Math.max(1, Math.round((bmp.height * w) / bmp.width));
        const c = document.createElement("canvas");
        c.width = w;
        c.height = h;
        const g = c.getContext("2d");
        g.fillStyle = "#fff";
        g.fillRect(0, 0, w, h);
        g.drawImage(bmp, 0, 0, w, h);
        bmp.close && bmp.close();
        const encode = (type, q) => new Promise((done) => c.toBlob(done, type, q));
        return encode("image/png")
          .then((png) => (png.size > BASE_PNG ? encode("image/jpeg", 0.9) : png))
          .then((b) => new Promise((done) => {
            const reader = new FileReader();
            reader.onload = () => done(String(reader.result));
            reader.readAsDataURL(b);
          }))
          .then((url) => this.setBase({ url, w, h, img: c, path: null }));
      })
      .catch(() => this.say("this picture cannot be read"));
  },

  // The picture under the drawing put (or, with null, taken away): the
  // drawing takes its shape; taken away, the drawing keeps its height.
  setBase(base) {
    if (base === this.base) return;
    this.change(() => {
      this.base = base;
      if (base) this.H = Math.max(HIGH[0], Math.min(HIGH[1], Math.round((W * base.h) / base.w)));
    });
    this.sendBase();
  },

  // The hub keeps the picture under the drawing as it is now.
  sendBase() {
    const base = this.base;
    const data = base ? base.url.replace(/^data:[^,]*,/, "") : null;
    this.pushEvent("sketch_base", { id: this.id, data }, (r) => {
      if (r && r.error) return this.say(r.error);
      if (base && r) base.path = r.base;
      if (base) this.say("under the drawing: " + (r && r.base));
      if (this.timer) { clearTimeout(this.timer); this.keep(); }
    });
  },

  showBase() {
    if (this.unbase) this.unbase.style.display = this.base ? "" : "none";
  },

  add(s) {
    s.id = "s" + this.next++;
    this.change(() => this.shapes.push(s));
  },

  // MARK: the pointer

  down(ev) {
    if (ev.button !== 0 || ev.ctrlKey) return;
    this.el.focus({ preventScroll: true });
    const p = this.at(ev);
    if (this.tool === "text") {
      ev.preventDefault();
      if (!this.input) this.openText(p);
      return;
    }
    try { this.canvas.setPointerCapture(ev.pointerId); } catch (e) { /* a pointer already gone */ }
    const c = this.color;
    switch (this.tool) {
      case "pen": this.now = { t: "pen", c, w: LINE, pts: [p.map(round)] }; break;
      case "rect": case "ellipse": this.now = { t: this.tool, c, x: p[0], y: p[1], w: 0, h: 0, from: p }; break;
      case "arrow": case "both": this.now = { t: "arrow", c, both: this.tool === "both", x1: p[0], y1: p[1], x2: p[0], y2: p[1] }; break;
      case "move": {
        const s = this.hit(p);
        this.selected = s ? s.id : null;
        if (s) { this.dragging = { from: p, before: this.snap() }; }
        this.paint();
        break;
      }
    }
  },

  move(ev) {
    const p = this.at(ev);
    this.hover = p;
    // Control held, no button: a line by hand follows the pointer.
    if (ev.ctrlKey && !ev.buttons && !this.input) {
      if (!this.now) this.now = { t: "pen", c: this.color, w: LINE, pts: [p.map(round)], control: true };
    } else if (this.now && this.now.control) {
      return this.endControl();
    }
    if (this.dragging) {
      const s = this.find(this.selected);
      const dx = p[0] - this.dragging.from[0], dy = p[1] - this.dragging.from[1];
      if (s) { this.shift(s, dx, dy); this.dragging.from = p; this.dragging.moved = true; this.paint(); }
      return;
    }
    const n = this.now;
    if (!n) return;
    if (n.t === "pen") {
      const last = n.pts[n.pts.length - 1];
      if (dist2(last, p) >= 4) n.pts.push(p.map(round));
    } else if (n.t === "arrow") {
      n.x2 = p[0]; n.y2 = p[1];
    } else {
      n.x = Math.min(n.from[0], p[0]); n.y = Math.min(n.from[1], p[1]);
      n.w = Math.abs(p[0] - n.from[0]); n.h = Math.abs(p[1] - n.from[1]);
    }
    this.paint();
  },

  // The line drawn with Control, ended.
  endControl() {
    const n = this.now;
    if (!n || !n.control) return;
    this.now = null;
    delete n.control;
    this.add(n);
  },

  up() {
    if (this.now && this.now.control) return;
    if (this.dragging) {
      const d = this.dragging;
      this.dragging = null;
      if (d.moved) {
        this.undos.push(d.before);
        this.redos = [];
        this.changed();
      }
      return;
    }
    const n = this.now;
    this.now = null;
    if (!n) return;
    // A click with ✎: a dot, kept once no second click makes it a double-click.
    if (n.t === "pen" && n.pts.length === 1) {
      if (this.dot && dist2(this.dot.pts[0], n.pts[0]) < 400) return this.paint();
      this.keepDot();
      this.dot = n;
      this.dotTimer = setTimeout(() => this.keepDot(), DOT_AFTER);
      return this.paint();
    }
    delete n.from;
    const big = n.t === "pen" ? true : n.t === "arrow" ? Math.hypot(n.x2 - n.x1, n.y2 - n.y1) > 10 : n.w > 6 && n.h > 6;
    if (!big) return this.paint();
    for (const k of ["x", "y", "w", "h", "x1", "y1", "x2", "y2"]) if (k in n) n[k] = round(n[k]);
    this.add(n);
  },

  keepDot() {
    const n = this.dot;
    this.dot = null;
    clearTimeout(this.dotTimer);
    if (n) this.add(n);
  },

  // A double-click: a text there (on a text: that text changed). The dot
  // its clicks made with ✎ is not kept.
  double(ev) {
    if (ev.ctrlKey) return;
    clearTimeout(this.dotTimer);
    this.dot = null;
    const p = this.at(ev);
    const s = this.hit(p);
    if (s && s.t === "text") this.openText([s.x, s.y], s);
    else this.openText(p);
  },

  shift(s, dx, dy) {
    if (s.pts) s.pts = s.pts.map(([x, y]) => [round(x + dx), round(y + dy)]);
    if ("x1" in s) { s.x1 += dx; s.y1 += dy; s.x2 += dx; s.y2 += dy; }
    if ("x" in s) { s.x += dx; s.y += dy; }
  },

  // The shape at p, the last drawn first.
  hit(p) {
    for (let i = this.shapes.length - 1; i >= 0; i--) {
      const s = this.shapes[i];
      if (s.t === "pen") {
        for (let j = 1; j < s.pts.length; j++) if (toSegment(p, s.pts[j - 1], s.pts[j]) < 10) return s;
        if (s.pts.length === 1 && Math.sqrt(dist2(p, s.pts[0])) < 10) return s;
      } else if (s.t === "arrow") {
        if (toSegment(p, [s.x1, s.y1], [s.x2, s.y2]) < 10) return s;
      } else {
        const b = this.box(s);
        if (p[0] >= b.x - 6 && p[0] <= b.x + b.w + 6 && p[1] >= b.y - 6 && p[1] <= b.y + b.h + 6) return s;
      }
    }
    return null;
  },

  // Where a shape is: x, y, w, h.
  box(s) {
    if (s.t === "text") {
      this.ctx.save();
      this.ctx.font = `${s.s}px ${FONT}`;
      const w = this.ctx.measureText(s.text).width;
      this.ctx.restore();
      return { x: s.x, y: s.y - s.s * 0.6, w, h: s.s * 1.2 };
    }
    if (s.t === "pen") {
      const xs = s.pts.map((p) => p[0]), ys = s.pts.map((p) => p[1]);
      const x = Math.min(...xs), y = Math.min(...ys);
      return { x, y, w: Math.max(...xs) - x, h: Math.max(...ys) - y };
    }
    if (s.t === "arrow") {
      const x = Math.min(s.x1, s.x2), y = Math.min(s.y1, s.y2);
      return { x, y, w: Math.abs(s.x2 - s.x1), h: Math.abs(s.y2 - s.y1) };
    }
    return { x: s.x, y: s.y, w: s.w, h: s.h };
  },

  // MARK: text

  // An input where the text goes: Enter keeps it, Esc does not (Enter and
  // Esc of a conversion are the input method's), and so does leaving it.
  openText(p, shape) {
    this.closeText(true);
    const input = document.createElement("input");
    input.className = "drawtext";
    input.value = shape ? shape.text : "";
    const size = shape ? shape.s : TEXT;
    input.style.font = `${size * this.k}px ${FONT}`;
    input.style.color = shape ? shape.c : this.color;
    input.style.left = this.ox + p[0] * this.k - 3 + "px";
    input.style.top = this.oy + (p[1] - size * 0.75) * this.k + "px";
    input.style.height = size * 1.5 * this.k + "px";
    input.style.width = Math.max(120, this.area.clientWidth - (this.ox + p[0] * this.k) - 8) + "px";
    this.input = input;
    this.textAt = { p, shape, size };
    input.addEventListener("keydown", (ev) => {
      ev.stopPropagation();
      if (ev.isComposing || ev.keyCode === 229) return;
      if (ev.key === "Enter") { ev.preventDefault(); this.closeText(true); this.el.focus({ preventScroll: true }); }
      if (ev.key === "Escape") { ev.preventDefault(); this.closeText(false); this.el.focus({ preventScroll: true }); }
    });
    input.addEventListener("blur", () => this.closeText(true));
    this.area.append(input);
    if (shape) this.selected = shape.id;
    this.paint();
    setTimeout(() => input.focus(), 0);
  },

  closeText(keep) {
    const input = this.input;
    if (!input) return;
    this.input = null;
    const { p, shape, size } = this.textAt;
    const text = input.value;
    input.remove();
    if (!keep) return this.paint();
    if (shape) {
      if (!text.trim()) this.change(() => { this.shapes = this.shapes.filter((s) => s !== shape); });
      else if (text !== shape.text) this.change(() => { shape.text = text; });
      else this.paint();
    } else if (text.trim()) {
      this.add({ t: "text", c: this.color, x: round(p[0]), y: round(p[1]), s: size, text });
    } else {
      this.paint();
    }
  },

  // MARK: keys

  key(ev) {
    if (ev.target !== this.el) return;
    const mod = ev.metaKey || ev.ctrlKey;
    if (mod && ev.key.toLowerCase() === "z") { ev.preventDefault(); return ev.shiftKey ? this.redo() : this.undo(); }
    if (mod && ev.key.toLowerCase() === "y") { ev.preventDefault(); return this.redo(); }
    if (mod && ev.key.toLowerCase() === "s") { ev.preventDefault(); return this.save(); }
    if (mod || ev.altKey) return;
    if ((ev.key === "Delete" || ev.key === "Backspace") && this.selected) {
      ev.preventDefault();
      const id = this.selected;
      return this.change(() => { this.shapes = this.shapes.filter((s) => s.id !== id); });
    }
    if (ev.key === "Escape") { this.selected = null; return this.paint(); }
    // T: a text where the pointer is (else in the middle).
    if (ev.key.toLowerCase() === "t") {
      ev.preventDefault();
      return this.openText(this.hover || [W / 2 - 100, this.H / 2]);
    }
    const tool = TOOLS.find((t) => t[3] === ev.key.toLowerCase());
    if (tool) { ev.preventDefault(); return this.use(tool[0]); }
    const n = parseInt(ev.key, 10);
    if (n >= 1 && n <= COLORS.length) { ev.preventDefault(); this.paintWith(COLORS[n - 1][0]); }
  },

  // MARK: painting

  paint() {
    const g = this.ctx;
    if (!this.k) return;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, this.canvas.width, this.canvas.height);
    g.setTransform(this.px * this.k, 0, 0, this.px * this.k, this.px * this.ox, this.px * this.oy);
    this.under(g);
    for (const s of this.shapes) {
      if (this.input && this.textAt.shape === s) continue;
      this.draw(g, s);
    }
    if (this.now) this.draw(g, this.now);
    if (this.dot) this.draw(g, this.dot);
    const sel = this.find(this.selected);
    if (sel) {
      const b = this.box(sel);
      g.save();
      g.strokeStyle = "#3b82f6";
      g.lineWidth = 1.5 / this.k;
      g.setLineDash([6 / this.k, 4 / this.k]);
      g.strokeRect(b.x - 8, b.y - 8, b.w + 16, b.h + 16);
      g.restore();
    }
  },

  draw(g, s) {
    g.save();
    g.strokeStyle = s.c;
    g.fillStyle = s.c;
    g.lineWidth = s.w && s.t === "pen" ? s.w : LINE;
    g.lineCap = "round";
    g.lineJoin = "round";
    switch (s.t) {
      case "pen": {
        const p = s.pts;
        g.beginPath();
        if (p.length === 1) {
          g.arc(p[0][0], p[0][1], g.lineWidth / 2, 0, Math.PI * 2);
          g.fill();
          break;
        }
        g.moveTo(p[0][0], p[0][1]);
        for (let i = 1; i < p.length - 1; i++) {
          g.quadraticCurveTo(p[i][0], p[i][1], (p[i][0] + p[i + 1][0]) / 2, (p[i][1] + p[i + 1][1]) / 2);
        }
        g.lineTo(p[p.length - 1][0], p[p.length - 1][1]);
        g.stroke();
        break;
      }
      case "rect":
        g.beginPath();
        if (g.roundRect) g.roundRect(s.x, s.y, s.w, s.h, 8);
        else g.rect(s.x, s.y, s.w, s.h);
        g.stroke();
        break;
      case "ellipse":
        g.beginPath();
        g.ellipse(s.x + s.w / 2, s.y + s.h / 2, s.w / 2, s.h / 2, 0, 0, Math.PI * 2);
        g.stroke();
        break;
      case "arrow":
        g.beginPath();
        g.moveTo(s.x1, s.y1);
        g.lineTo(s.x2, s.y2);
        g.stroke();
        this.head(g, s.x1, s.y1, s.x2, s.y2);
        if (s.both) this.head(g, s.x2, s.y2, s.x1, s.y1);
        break;
      case "text":
        g.font = `${s.s}px ${FONT}`;
        g.textBaseline = "middle";
        g.fillText(s.text, s.x, s.y);
        break;
    }
    g.restore();
  },

  // An arrow's head at (x2, y2), coming from (x1, y1).
  head(g, x1, y1, x2, y2) {
    const a = Math.atan2(y2 - y1, x2 - x1), l = 20, spread = 0.45;
    g.beginPath();
    g.moveTo(x2, y2);
    g.lineTo(x2 - l * Math.cos(a - spread), y2 - l * Math.sin(a - spread));
    g.lineTo(x2 - l * Math.cos(a + spread), y2 - l * Math.sin(a + spread));
    g.closePath();
    g.fill();
  },

  // White, and the picture under the drawing if there is one (W × H).
  under(g) {
    g.fillStyle = "#fff";
    g.fillRect(0, 0, W, this.H);
    const img = this.base && this.base.img;
    if (img && (img.complete === undefined || img.complete)) g.drawImage(img, 0, 0, W, this.H);
  },

  // MARK: copy

  // How many of the picture's pixels a unit of the drawing is: 1, or, over
  // a picture, as many as keep the picture's own pixels.
  scale() {
    return this.base && this.base.w ? this.base.w / W : 1;
  },

  // The picture, on white or over the picture under it, as a PNG.
  picture() {
    const k = this.scale();
    const c = document.createElement("canvas");
    c.width = Math.round(W * k);
    c.height = Math.round(this.H * k);
    const g = c.getContext("2d");
    g.setTransform(k, 0, 0, k, 0, 0);
    this.under(g);
    for (const s of this.shapes) this.draw(g, s);
    return new Promise((done) => c.toBlob(done, "image/png"));
  },

  copy() {
    this.keepDot();
    this.closeText(true);
    if (this.timer) { clearTimeout(this.timer); this.keep(); }
    const png = this.picture();
    const text = this.describe();
    if (navigator.clipboard && window.ClipboardItem) {
      navigator.clipboard
        .write([new ClipboardItem({ "image/png": png, "text/plain": new Blob([text], { type: "text/plain" }) })])
        .then(() => this.say("copied: Ctrl-V in Claude Code for the picture, ⌘V for its shapes as text"))
        .catch((e) => this.say("not copied (" + e.message + "): the picture is written to .kiri/sketch/"));
    } else {
      this.say("no clipboard here (only on 127.0.0.1 or localhost): the picture is written to .kiri/sketch/");
    }
    this.write(png, null);
  },

  // The shapes and the picture written now, nothing on the clipboard.
  save() {
    this.keepDot();
    this.closeText(true);
    if (this.timer) { clearTimeout(this.timer); this.keep(); }
    this.write(this.picture(), (path) => this.say("saved: " + path));
  },

  // The picture to the hub, written beside the shapes; `done` with its path.
  write(png, done) {
    png.then((blob) => {
      const reader = new FileReader();
      reader.onload = () => {
        const b64 = String(reader.result).replace(/^data:[^,]*,/, "");
        this.pushEvent("sketch_png", { id: this.id, png: b64 }, (r) => {
          if (r && r.error) this.say(r.error);
          else if (done && r) done(r.png);
        });
      };
      reader.readAsDataURL(blob);
    });
  },

  // The shapes as text, for the AI: the boxes and ellipses named (B1, E1),
  // each with the text in it as its label and the shape it is in; the
  // arrows by the shapes their ends touch; the rest of the text; how many
  // lines are by hand (those only the picture shows).
  describe() {
    const named = [], arrows = [], texts = [];
    let lines = 0, nb = 0, ne = 0;
    for (const s of this.shapes) {
      if (s.t === "rect") named.push({ s, name: "B" + ++nb, kind: "box" });
      else if (s.t === "ellipse") named.push({ s, name: "E" + ++ne, kind: "ellipse" });
      else if (s.t === "arrow") arrows.push(s);
      else if (s.t === "text") texts.push(s);
      else lines++;
    }
    const inside = (b, x, y, m = 0) => x >= b.x - m && x <= b.x + b.w + m && y >= b.y - m && y <= b.y + b.h + m;
    const area = (n) => n.s.w * n.s.h;
    // The smallest named shape the point is in (with a margin, for an arrow's end).
    const at = (x, y, m = 0, but = null) =>
      named.filter((n) => n !== but && inside(n.s, x, y, m)).sort((a, b) => area(a) - area(b))[0];
    const labels = new Map(named.map((n) => [n, []]));
    const loose = [];
    for (const t of texts) {
      const b = this.box(t);
      const n = at(b.x + b.w / 2, b.y + b.h / 2);
      if (n) labels.get(n).push(t.text);
      else loose.push(t);
    }
    const out = [];
    const files = this.files;
    const k = this.scale();
    const size = `${W}×${this.H}, x and y from the top left`;
    if (this.base) {
      out.push(`A drawing over a picture (${size}; a unit is ${+k.toFixed(3)} of the picture's pixels).` +
        (files ? ` The drawing with its marks ${files.png}, its shapes ${files.json}` : "") +
        (this.base.path ? `, the picture under it without the marks ${this.base.path}.` : files ? "." : ""));
    } else {
      out.push(files
        ? `A drawing (${size}): the picture ${files.png}, its shapes ${files.json}.`
        : `A drawing (${size}).`);
    }
    const color = (s) => (s.c === COLORS[0][0] ? "" : ` (${(COLORS.find((c) => c[0] === s.c) || [0, s.c])[1]})`);
    for (const n of named) {
      const s = n.s;
      const label = labels.get(n).length ? ` "${labels.get(n).join(" / ")}"` : "";
      const outer = named.filter((o) => o !== n && area(o) > area(n) && inside(o.s, s.x, s.y) && inside(o.s, s.x + s.w, s.y + s.h))
        .sort((a, b) => area(a) - area(b))[0];
      out.push(`- ${n.kind} ${n.name}${label}${color(s)} at ${s.x},${s.y}, ${s.w}×${s.h}${outer ? `, inside ${outer.name}` : ""}`);
    }
    const end = (x, y) => {
      const n = at(x, y, 24);
      if (!n) return `(${round(x)},${round(y)})`;
      const label = labels.get(n)[0];
      return label ? `${n.name} "${label}"` : n.name;
    };
    for (const a of arrows) {
      out.push(`- arrow ${end(a.x1, a.y1)} ${a.both ? "<->" : "->"} ${end(a.x2, a.y2)}${color(a)}`);
    }
    for (const t of loose) out.push(`- text "${t.text}"${color(t)} at ${t.x},${t.y}`);
    if (lines) out.push(`- ${lines} line${lines > 1 ? "s" : ""} drawn by hand (see the picture)`);
    if (!this.shapes.length) out.push("- (nothing drawn)");
    return out.join("\n") + "\n";
  },
};

export default Draw;
