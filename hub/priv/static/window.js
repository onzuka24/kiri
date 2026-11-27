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
    hooks: Object.assign({ FogMap, Mermaid, Copy }, window.kiriHooks || {}),
  });
  live.connect();
})();
