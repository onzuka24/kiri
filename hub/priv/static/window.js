// The window's page (#149): connects the LiveView (the token from the URL
// goes with it), draws the fog map on canvases and the Mermaid diagrams.
// Files' contents are only ever put in as text; the diagrams come from
// mermaid.js with securityLevel "strict".
(() => {
  const conf = document.body.dataset;
  const fade = Number(conf.fade);
  const token = new URLSearchParams(location.search).get("t") || "";
  const csrf = document.querySelector("meta[name='csrf-token']").content;

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }

  // Each file a column of its lines; a changed line is lit and fades.
  const maps = new Set();
  const FogMap = {
    mounted() { maps.add(this); this.take(); },
    updated() { this.take(); },
    destroyed() { maps.delete(this); },
    take() {
      const d = this.el.dataset;
      this.lines = Number(d.lines);
      this.shape = JSON.parse(d.shape);
      this.heat = JSON.parse(d.heat);
      this.skew = Date.now() - Number(d.now);
      this.draw();
    },
    draw() {
      const cv = this.el, H = cv.height, n = Math.max(this.lines, 1), h = H / n;
      const now = Date.now() - this.skew;
      const g = cv.getContext("2d");
      g.clearRect(0, 0, cv.width, H);
      g.fillStyle = "#3a4250";
      this.shape.forEach(([ind, len], i) => {
        if (len > ind) g.fillRect(ind, i * h, len - ind, Math.max(h - (h >= 3 ? 1 : 0), 1));
      });
      for (const [i, t] of this.heat) {
        const a = 1 - (now - t) / fade;
        if (a > 0) {
          g.fillStyle = `rgba(226,230,238,${(0.9 * a).toFixed(3)})`;
          g.fillRect(0, i * h, cv.width, Math.max(h, 1));
        }
      }
    },
  };
  setInterval(() => maps.forEach(m => m.draw()), 500);

  // mermaid.js is loaded only when there is a diagram to draw.
  let mermaidP = null, dn = 0;
  function loadMermaid() {
    if (!mermaidP) mermaidP = new Promise((ok, no) => {
      const s = document.createElement("script");
      s.src = conf.mermaid;
      s.onload = ok;
      s.onerror = () => no(new Error("could not load " + conf.mermaid));
      document.head.append(s);
    }).then(() => mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: "dark" }));
    return mermaidP;
  }

  const Mermaid = {
    mounted() { this.draw(); },
    updated() { this.draw(); },
    async draw() {
      const src = this.el.dataset.src, out = this.el.lastElementChild;
      if (this.src === src) return;
      this.src = src;
      try {
        await loadMermaid();
      } catch (e) {
        out.replaceChildren(el("div", "err", e.message));
        return;
      }
      try {
        const { svg } = await mermaid.render("kv" + (++dn), src);
        if (this.src === src) out.innerHTML = svg;
      } catch (e) {
        if (this.src === src) out.replaceChildren(el("div", "err", String(e.message || e)));
      }
    },
  };

  // A key just made (#154, the window's keys): its URL selected on focus,
  // and copied by the button (127.0.0.1 is a secure context for it).
  const Copy = {
    mounted() {
      const input = this.el.querySelector("input"), button = this.el.querySelector("button");
      input.addEventListener("focus", () => input.select());
      button.addEventListener("click", () => {
        const done = () => { button.textContent = "copied"; };
        // Where the browser lets no page write the clipboard: selected, for Cmd-C.
        const byHand = () => { input.focus(); input.select(); button.textContent = "Cmd-C to copy"; };
        const old = () => { input.select(); if (document.execCommand("copy")) done(); else byHand(); };
        if (navigator.clipboard) navigator.clipboard.writeText(input.value).then(done, old);
        else old();
      });
    },
  };

  // The fog's page (#173): each file a panel of its lines' shapes, under a
  // fog drawn here and drifting. What kiri's windows show is clear, and the
  // fog thickens away from it; in a deep fog the lines changed since it
  // came are under a whiter fog; lines changed lately are lit and fade;
  // the ghosts' reports are marks at their lines. The density and the
  // noise are those of tools/fog_demo.py (#171), on cells of CELL pixels.
  const CELL = 6;
  const FOG = [172, 182, 198], DEEP = [236, 240, 246];
  const hash2 = (ix, iy) => {
    let n = (Math.imul(ix, 374761393) + Math.imul(iy, 668265263)) >>> 0;
    n = Math.imul(n ^ (n >>> 13), 1274126177) >>> 0;
    return ((n ^ (n >>> 16)) & 0xffff) / 65535;
  };
  const smooth = (t) => (t = Math.min(Math.max(t, 0), 1), t * t * (3 - 2 * t));
  const vnoise = (x, y) => {
    const ix = Math.floor(x), iy = Math.floor(y), fx = smooth(x - ix), fy = smooth(y - iy);
    const a = hash2(ix, iy), b = hash2(ix + 1, iy), c = hash2(ix, iy + 1), d = hash2(ix + 1, iy + 1);
    const top = a + (b - a) * fx, bot = c + (d - c) * fx;
    return top + (bot - top) * fy;
  };
  const fbm = (x, y, t) =>
    0.65 * vnoise(x * 0.10 + t * 0.35, y * 0.16 + t * 0.05) + 0.35 * vnoise(x * 0.27 - t * 0.5, y * 0.4 + 7.3);
  const clamp = (v) => Math.min(Math.max(v, 0), 1);
  const rgba = ([r, g, b], a) => `rgba(${r},${g},${b},${a.toFixed(3)})`;

  const panels = new Set();
  const FogPanel = {
    mounted() { panels.add(this); this.take(); },
    updated() { this.take(); },
    destroyed() { panels.delete(this); },
    take() {
      const d = this.el.dataset;
      this.lines = Math.max(Number(d.lines), 1);
      this.shape = JSON.parse(d.shape);
      this.heat = JSON.parse(d.heat);
      this.view = JSON.parse(d.view);     // [top, bottom, cursor, current]
      this.deep = new Set(JSON.parse(d.deep));
      this.marks = JSON.parse(d.marks);   // [line, severity]
      this.skew = Date.now() - Number(d.now);
      this.base = null;                   // the lines' shapes, drawn once
    },
    // The distance (in lines) from the nearest stretch kiri's windows show.
    dist(line) {
      let best = Infinity;
      for (const [top, bottom] of this.view) {
        best = Math.min(best, line < top ? top - line : line >= bottom ? line - bottom + 1 : 0);
      }
      return best;
    },
    draw(t) {
      const cv = this.el, W = cv.width, H = cv.height, h = H / this.lines;
      const g = cv.getContext("2d");
      if (!this.base) {
        this.base = document.createElement("canvas");
        this.base.width = W; this.base.height = H;
        const b = this.base.getContext("2d"), sx = W / 120;
        b.fillStyle = "#15181d"; b.fillRect(0, 0, W, H);
        b.fillStyle = "#4a5262";
        this.shape.forEach(([ind, len], i) => {
          if (len > ind) b.fillRect(ind * sx, i * h, (len - ind) * sx, Math.max(h - (h >= 3 ? 1 : 0), 1));
        });
      }
      g.drawImage(this.base, 0, 0);
      // The fog, a value a cell: thick away from the person's screen, white
      // over the deep fog's lines, drifting with the noise. Drawn one pixel a
      // cell and stretched smooth (as the demo's image is interpolated).
      const cols = Math.ceil(W / CELL), rows = Math.ceil(H / CELL), lpc = CELL / h;   // lines a cell spans
      if (!this.fogc || this.fogc.width !== cols || this.fogc.height !== rows) {
        this.fogc = document.createElement("canvas"); this.fogc.width = cols; this.fogc.height = rows;
        this.deepc = document.createElement("canvas"); this.deepc.width = cols; this.deepc.height = rows;
      }
      const fog = new ImageData(cols, rows), deepFog = new ImageData(cols, rows);
      let anyDeep = false;
      for (let cy = 0; cy < rows; cy++) {
        const l0 = Math.floor(cy * lpc), l1 = Math.max(l0, Math.ceil((cy + 1) * lpc) - 1);
        let df = Infinity, deep = false;
        for (let l = l0; l <= l1; l++) { df = Math.min(df, this.dist(l)); deep = deep || this.deep.has(l); }
        anyDeep = anyDeep || deep;
        const cells = df === Infinity ? 12 : df / Math.max(lpc, 1);   // in cells, as the demo counts rows
        const ad = cells <= 0 ? 0 : smooth(cells / 1.5) * Math.min(1, 0.5 + 0.1 * cells);
        for (let cx = 0; cx < cols; cx++) {
          const n = fbm(cx, cy, t), i = (cy * cols + cx) * 4;
          fog.data.set(FOG, i);
          fog.data[i + 3] = 255 * clamp(ad * (0.7 + (n - 0.5) * 1.2)) * 0.6;
          if (deep) {
            deepFog.data.set(DEEP, i);
            deepFog.data[i + 3] = 255 * clamp(0.7 + (n - 0.5) * 0.7) * 0.8;
          }
        }
      }
      g.imageSmoothingEnabled = true;
      this.fogc.getContext("2d").putImageData(fog, 0, 0);
      g.drawImage(this.fogc, 0, 0, W, H);
      // Lit lines, fading (through the person's fog, under the deep fog).
      const now = Date.now() - this.skew;
      for (const [i, at] of this.heat) {
        const a = 1 - (now - at) / fade;
        if (a > 0) { g.fillStyle = `rgba(255,190,110,${(0.7 * a).toFixed(3)})`; g.fillRect(0, i * h, W, Math.max(h, 1)); }
      }
      if (anyDeep) {
        this.deepc.getContext("2d").putImageData(deepFog, 0, 0);
        g.drawImage(this.deepc, 0, 0, W, H);
      }
      // kiri's windows: their edges, and the cursor.
      for (const [top, bottom, cursor, current] of this.view) {
        g.strokeStyle = current ? "rgba(120,200,255,0.9)" : "rgba(120,200,255,0.45)";
        g.strokeRect(0.5, top * h + 0.5, W - 1, Math.max((bottom - top) * h - 1, 1));
        g.fillStyle = current ? "#78c8ff" : "#4f86a8";
        g.fillRect(0, cursor * h, 4, Math.max(h, 2));
      }
      for (const [line, sev] of this.marks) {
        g.fillStyle = sev === "warning" ? "#e5c07b" : sev === "info" ? "#61afef" : "#e06c75";
        g.fillRect(W - 5, line * h, 5, Math.max(h, 3));
      }
    },
  };
  // One loop for every panel, as long as the page is seen (the browser stops
  // it when not), at most every 60 ms.
  let lastFrame = 0;
  const frame = (ms) => {
    if (ms - lastFrame > 60) { lastFrame = ms; panels.forEach((p) => p.draw(ms / 1000)); }
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);

  // The editor page (#159) names the person's connection to kiri: the name
  // is kept in this browser, and a new one takes a reload.
  const store = (() => { try { return window.localStorage; } catch (e) { return null; } })();
  const name = (store && store.getItem("kiri-name")) || "";
  const nameBox = document.getElementById("name");
  if (nameBox) {
    nameBox.value = name;
    nameBox.addEventListener("change", () => {
      try { store && store.setItem("kiri-name", nameBox.value.trim()); } catch (e) { /* not kept */ }
      location.reload();
    });
  }

  const live = new LiveView.LiveSocket("/live", Phoenix.Socket, {
    params: { _csrf_token: csrf, t: token, name },
    hooks: Object.assign({ FogMap, Mermaid, Copy, FogPanel }, window.kiriHooks || {}),
  });
  live.connect();
})();
