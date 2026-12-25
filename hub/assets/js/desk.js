// The desk (#192): panels on one page, moved by their bars and sized by
// their corners (the Desk hook), some of them terminals (the Term hook,
// xterm.js) of KiriHub.Term, through each panel's own LiveView
// (KiriHubWeb.TermLive), a web panel a frame of an app on this machine
// (the Web hook, #225). Where a panel is goes to the hub as shares of the
// desk's size once it is let go, so that the desk fits any window.
//
// window.js makes the LiveSocket and takes the hooks of window.kiriHooks.
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import css from "@xterm/xterm/css/xterm.css";
import Draw from "./draw.js";

const style = document.createElement("style");
style.textContent = css;
document.head.append(style);

const theme = {
  background: "#15181d", foreground: "#c8ccd4", cursor: "#e6e9ef", selectionBackground: "#3a4250",
  black: "#15181d", red: "#e06c75", green: "#98c379", yellow: "#e5c07b", blue: "#61afef",
  magenta: "#c678dd", cyan: "#56b6c2", white: "#c8ccd4",
  brightBlack: "#5c6370", brightRed: "#e88a92", brightGreen: "#b5d99c", brightYellow: "#f0d197",
  brightBlue: "#8cc4f5", brightMagenta: "#d7a1e7", brightCyan: "#7fcbd4", brightWhite: "#e6e9ef",
};

function bytes(b64) {
  const s = atob(b64), out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

// A terminal: what KiriHub.Term kept (asked for once mounted), then what
// comes; `e` is where a piece ends in all the terminal has shown, so that
// none is drawn twice.
const Term = {
  mounted() {
    this.at = -1;
    this.term = new Terminal({
      fontFamily: "ui-monospace, Menlo, monospace", fontSize: 13, lineHeight: 1.1, cursorBlink: true,
      scrollback: 5000, theme,
    });
    this.fit = new FitAddon();
    this.term.loadAddon(this.fit);
    this.term.open(this.el);
    this.term.onData((d) => this.pushEvent("input", { d }));
    // Named for the panel: what is pushed goes to every hook of the page.
    this.handleEvent("out:" + this.el.dataset.id, ({ d, e }) => {
      if (this.at < 0 || e <= this.at) return;
      this.term.write(bytes(d));
      this.at = e;
    });
    this.size = "";
    this.resized();
    new ResizeObserver(() => this.resized()).observe(this.el);
    this.pushEvent("attach", {}, ({ d, e }) => {
      if (d) this.term.write(bytes(d));
      this.at = e;
    });
  },

  // The panel's size in cells (none while it is hidden in the dock).
  resized() {
    if (!this.el.offsetWidth || !this.el.offsetHeight) return;
    try { this.fit.fit(); } catch (e) { return; }
    const size = `${this.term.cols}x${this.term.rows}`;
    if (size === this.size) return;
    this.size = size;
    this.pushEvent("resize", { cols: this.term.cols, rows: this.term.rows });
  },

  destroyed() { this.term.dispose(); },
};

// The desk: drag a panel by its bar, size it by its right edge, its foot or
// the corner between them (#247: outside the body, so that the body's
// scroll bars stay free), bring it to the front by touching it, double-click its bar to fill the desk. A panel
// the status brought to the front lights up a moment.
const Desk = {
  mounted() {
    this.handleEvent("desk-focus", ({ id }) => {
      const panel = document.getElementById("panel-" + id);
      if (!panel) return;
      panel.classList.remove("lit");
      void panel.offsetWidth;   // again, if it is lit already
      panel.classList.add("lit");
      setTimeout(() => panel.classList.remove("lit"), 1200);
    });
    this.el.addEventListener("pointerdown", (ev) => this.down(ev));
    this.el.addEventListener("dblclick", (ev) => {
      const bar = ev.target.closest("[data-drag]");
      if (bar && !ev.target.closest("button")) this.pushEvent("max", { id: bar.closest(".panel").dataset.id });
    });
  },

  down(ev) {
    const panel = ev.target.closest(".panel");
    if (!panel) return;
    const top = Math.max(0, ...[...this.el.querySelectorAll(".panel")].map((p) => Number(p.dataset.z) || 0));
    if (Number(panel.dataset.z) < top) this.pushEvent("front", { id: panel.dataset.id });
    const drag = ev.target.closest("[data-drag]"), grip = ev.target.closest("[data-resize]");
    if ((!drag && !grip) || ev.target.closest("button") || panel.classList.contains("max")) return;
    ev.preventDefault();
    const desk = this.el.getBoundingClientRect(), box = panel.getBoundingClientRect();
    const start = { x: ev.clientX, y: ev.clientY, left: box.left - desk.left, top: box.top - desk.top, w: box.width, h: box.height };
    const axes = grip ? grip.dataset.resize || "xy" : "";
    this.el.classList.add("moving");
    if (grip) this.el.style.cursor = getComputedStyle(grip).cursor;
    const move = (e) => {
      const dx = e.clientX - start.x, dy = e.clientY - start.y;
      if (grip) {
        if (axes.includes("x")) panel.style.width = Math.max(160, start.w + dx) + "px";
        if (axes.includes("y")) panel.style.height = Math.max(90, start.h + dy) + "px";
      } else {
        panel.style.left = Math.min(desk.width - 60, Math.max(-start.w + 60, start.left + dx)) + "px";
        panel.style.top = Math.min(desk.height - 24, Math.max(0, start.top + dy)) + "px";
      }
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      this.el.classList.remove("moving");
      this.el.style.cursor = "";
      const b = panel.getBoundingClientRect();
      this.pushEvent("place", {
        id: panel.dataset.id,
        x: (b.left - desk.left) / desk.width, y: (b.top - desk.top) / desk.height,
        w: b.width / desk.width, h: b.height / desk.height,
      });
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  },
};

// A web panel (#225): its frame loaded again by ⟳ and on a save in kiri
// (when the panel says so), and the panel brought to the front when its
// frame is clicked (a frame's clicks do not reach the page: the page only
// loses the focus to it).
const Web = {
  mounted() {
    this.el.addEventListener("click", (ev) => { if (ev.target.closest("[data-reload]")) this.reload(); });
    this.handleEvent("reload:" + this.el.dataset.id, () => this.reload());
    this.blur = () => setTimeout(() => {
      const frame = this.frame(), panel = this.el.closest(".panel");
      if (!frame || !panel || document.activeElement !== frame) return;
      const top = Math.max(0, ...[...document.querySelectorAll(".desk .panel")].map((p) => Number(p.dataset.z) || 0));
      if (Number(panel.dataset.z) < top) this.pushEvent("front", { id: this.el.dataset.id });
    });
    window.addEventListener("blur", this.blur);
  },

  frame() { return this.el.querySelector("iframe"); },

  // Its address again: a frame of another origin cannot be told to reload
  // (so a page the app went to in the frame is left for the panel's).
  reload() {
    const frame = this.frame();
    if (frame) frame.src = frame.getAttribute("src");
  },

  destroyed() { window.removeEventListener("blur", this.blur); },
};

window.kiriHooks = Object.assign(window.kiriHooks || {}, { Term, Desk, Web, Draw });
