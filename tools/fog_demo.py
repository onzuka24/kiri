#!/usr/bin/env python3
"""霧の見た目の試作（#171）。kiri 本体とは別に、霧の描き方を端末で見比べる。

Ghostty かターミナル.app の中で走らせる（Claude Code の `!` ではなく、別の分割か窓で）:
    python3 tools/fog_demo.py

キー: 1〜6 見た目を選ぶ / j k 晴れた所を動かす / space 流れを止める /
      r 画像の細かさ（6 のとき）/ q 終わる
      切り分け: s 同期した描画（?2026）/ d 画像を 2 枚で入れ替える / t 変わらない文字を送らない

2026-11-27 に Ghostty で見比べて、6（半透明の画像を文字の上に重ねる）を選んだ。ターミナル.app
では 5。霧のちらつきは s か d のどちらかで消える（全部オフにするとちらつく）。

見た目を変えるときに触る所: 霧の色は `Term.fog`、濃淡は `Demo.density`（画像は `overlay` の
`ad`）、ゆらぎは `fbm`（流れる速さは `t` の係数）、画像の濃さの上限は `overlay` の `* 0.8`。
Python の標準ライブラリだけで書いてある。
"""
import base64
import fcntl
import math
import os
import re
import select
import struct
import sys
import termios
import time
import tty
import unicodedata
import zlib

SAMPLE = r'''use std::collections::HashMap;

/// 霧の中の 1 つのバッファ。晴らしたときに差分を作る。
pub struct Fog {
    base: HashMap<usize, String>,
    members: Vec<u64>,
    deep: bool,
}

impl Fog {
    pub fn new() -> Self {
        Fog { base: HashMap::new(), members: Vec::new(), deep: false }
    }

    // 霧を立てる。全バッファの中身を覚える。
    pub fn enter(&mut self, bufs: &[Buffer]) {
        for b in bufs {
            self.base.insert(b.id, b.text.to_string());
        }
        self.deep = true;
    }

    pub fn clear(&mut self, bufs: &[Buffer]) -> Vec<String> {
        let mut diffs = Vec::new();
        for b in bufs {
            let Some(old) = self.base.get(&b.id) else { continue };
            if *old != b.text.to_string() {
                diffs.push(unified(old, &b.text.to_string(), 3));
            }
        }
        self.base.clear();
        self.deep = false;
        diffs
    }

    pub fn join(&mut self, conn: u64) -> usize {
        if !self.members.contains(&conn) {
            self.members.push(conn);
        }
        self.members.len()
    }
}

fn unified(a: &str, b: &str, context: usize) -> String {
    let lines = myers(a, b);
    format!("--- a\n+++ b\n{}", hunks(&lines, context))
}
'''

KEYWORDS = r"\b(?:fn|let|mut|pub|use|struct|impl|for|in|if|else|match|return|const|self|Self|as|while|continue)\b"
TOKEN = re.compile(r'(//.*$)|("(?:[^"\\]|\\.)*")|(' + KEYWORDS + r')|(\b[A-Z][A-Za-z0-9_]*\b)|(\b\d+\b)')

NAMES = {
    1: "いま（灰一色）",
    2: "半透明＋濃淡",
    3: "漂う霧",
    4: "漂う霧＋粒",
    5: "256 色（ターミナル.app 用）",
    6: "画像を重ねる（Ghostty）",
}


def width(ch):
    return 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1


def fit(s, cols):
    """表示幅で cols 桁に切りそろえる（文字の数で切ると、全角で折り返して画面が流れる）。"""
    out, w = [], 0
    for ch in s:
        cw = width(ch)
        if w + cw > cols:
            break
        out.append(ch)
        w += cw
    return "".join(out) + " " * (cols - w)


def mix(a, b, t):
    t = 0.0 if t < 0 else 1.0 if t > 1 else t
    return (int(a[0] + (b[0] - a[0]) * t), int(a[1] + (b[1] - a[1]) * t), int(a[2] + (b[2] - a[2]) * t))


def clamp(v, lo=0.0, hi=1.0):
    return lo if v < lo else hi if v > hi else v


def smooth(t):
    t = clamp(t)
    return t * t * (3 - 2 * t)


def hash2(ix, iy):
    n = (ix * 374761393 + iy * 668265263) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
    return ((n ^ (n >> 16)) & 0xFFFF) / 65535.0


def vnoise(x, y):
    ix, iy = math.floor(x), math.floor(y)
    fx, fy = smooth(x - ix), smooth(y - iy)
    a, b = hash2(ix, iy), hash2(ix + 1, iy)
    c, d = hash2(ix, iy + 1), hash2(ix + 1, iy + 1)
    top = a + (b - a) * fx
    bot = c + (d - c) * fx
    return top + (bot - top) * fy


def fbm(x, y, t):
    """0〜1 の霧の濃さのゆらぎ。x はセルの列、y はセルの半分の高さで数える。"""
    return 0.65 * vnoise(x * 0.10 + t * 0.35, y * 0.16 + t * 0.05) + 0.35 * vnoise(x * 0.27 - t * 0.5, y * 0.4 + 7.3)


class Term:
    def __init__(self):
        self.fd = sys.stdin.fileno()
        self.saved = termios.tcgetattr(self.fd)
        tty.setcbreak(self.fd)
        self.write("\x1b[?1049h\x1b[?25l")
        self.bg, self.fg = self.query_colors()
        light = sum(self.bg) / 3 > 128
        self.light = light
        self.fog = (240, 242, 246) if light else (172, 182, 198)
        self.palette = {
            "fg": self.fg,
            "comment": (100, 130, 160) if not light else (90, 110, 130),
            "string": (150, 200, 120) if not light else (40, 130, 40),
            "keyword": (225, 140, 90) if not light else (170, 60, 20),
            "type": (100, 185, 225) if not light else (20, 100, 160),
            "number": (200, 160, 225) if not light else (120, 60, 160),
        }
        prog = os.environ.get("TERM_PROGRAM", "")
        self.kitty = prog.lower() in ("ghostty", "kitty", "wezterm") or "KITTY_WINDOW_ID" in os.environ

    def write(self, s):
        os.write(sys.stdout.fileno(), s.encode())

    def read_reply(self, timeout):
        buf = b""
        end = time.time() + timeout
        while time.time() < end:
            r, _, _ = select.select([self.fd], [], [], max(0, end - time.time()))
            if not r:
                break
            buf += os.read(self.fd, 256)
            if buf.endswith(b"\x07") or buf.endswith(b"\x1b\\"):
                break
        return buf

    def query_colors(self):
        def parse(reply, default):
            m = re.search(rb"rgb:([0-9a-fA-F]+)/([0-9a-fA-F]+)/([0-9a-fA-F]+)", reply)
            if not m:
                return default
            return tuple(int(v[:2], 16) for v in m.groups())

        self.write("\x1b]11;?\x1b\\")
        bg = parse(self.read_reply(0.3), (30, 30, 30))
        self.write("\x1b]10;?\x1b\\")
        fg = parse(self.read_reply(0.3), (215, 215, 215))
        return bg, fg

    def size(self):
        s = os.get_terminal_size()
        try:
            raw = fcntl.ioctl(sys.stdout.fileno(), termios.TIOCGWINSZ, b"\0" * 8)
            _, _, px, py = struct.unpack("HHHH", raw)
        except OSError:
            px = py = 0
        return s.columns, s.lines, px, py

    def close(self):
        self.write("\x1b_Ga=d,d=I,i=77,q=2\x1b\\\x1b_Ga=d,d=I,i=78,q=2\x1b\\")
        self.write("\x1b[0m\x1b[?25h\x1b[?1049l")
        termios.tcsetattr(self.fd, termios.TCSADRAIN, self.saved)


def colorize(term):
    lines = []
    for text in SAMPLE.split("\n"):
        cells = []
        pos = 0
        for m in TOKEN.finditer(text):
            for ch in text[pos:m.start()]:
                cells.append((ch, term.palette["fg"]))
            kind = ["comment", "string", "keyword", "type", "number"][m.lastindex - 1]
            for ch in m.group(0):
                cells.append((ch, term.palette[kind]))
            pos = m.end()
        for ch in text[pos:]:
            cells.append((ch, term.palette["fg"]))
        lines.append(cells)
    return lines


def rgb(p, c):
    return f"{p};2;{c[0]};{c[1]};{c[2]}"


class Demo:
    def __init__(self, term):
        self.term = term
        self.lines = colorize(term)
        self.style = 6 if term.kitty else 5
        self.cur = 18
        self.reach = 3  # :Fog 3
        self.t = 0.0
        self.moving = True
        self.res = 2
        self.overlay_on = False
        self.last_ms = 0.0
        self.last_kb = 0.0
        self.sync = True      # ?2026: 1 回分をまとめて見せる
        self.double = True    # 画像を 2 枚で入れ替える（消えている間を作らない）
        self.skip = True      # 変わらない文字は送らない
        self.img = 77
        self.last_text = None

    # 晴れた所からの距離（行）。0 なら晴れている。
    def dist(self, line):
        lo, hi = self.cur - self.reach, self.cur + self.reach
        return lo - line if line < lo else line - hi if line > hi else 0

    def density(self, d):
        """距離から霧の濃さ（濃淡）。"""
        return 0.0 if d <= 0 else min(1.0, 0.42 + 0.11 * d)

    def cell(self, x, y, d, ch, col):
        """1 つのセルの (文字色, 背景色, 文字)。"""
        st, term, bg = self.style, self.term, self.term.bg
        if d == 0:
            return rgb(38, col), "49", ch
        if st == 1:
            return "38;5;244", "49", ch
        if st == 2:
            return rgb(38, mix(col, bg, self.density(d) * 0.8)), "49", ch
        if st in (3, 4):
            n = fbm(x, y * 2, self.t)
            a = clamp(self.density(d) * 0.75 + (n - 0.5) * 0.9, 0.08, 0.97)
            mist = mix(bg, term.fog, 0.28)
            cbg = mix(bg, term.fog, a * 0.2)
            if st == 4 and ch == " ":
                n2 = fbm(x * 3.1 + 11, y * 5.3, self.t * 1.7)
                if n2 > 0.66:
                    return rgb(38, mix(cbg, term.fog, 0.18 + 0.5 * (n2 - 0.66))), rgb(48, cbg), "·"
            return rgb(38, mix(col, mist, a * 0.85)), rgb(48, cbg), ch
        if st == 5:
            n = fbm(x, y * 2, self.t)
            a = clamp(self.density(d) * 0.75 + (n - 0.5) * 0.8)
            if term.light:
                fg = 244 + int(round(10 * a))
                cbg = "48;5;255" if a > 0.7 else "49"
            else:
                fg = 250 - int(round(13 * a))
                cbg = "48;5;235" if a > 0.72 else "49"
            return f"38;5;{min(255, max(232, fg))}", cbg, ch
        if st == 6:
            return rgb(38, mix(col, bg, self.density(d) * 0.35)), "49", ch
        return rgb(38, col), "49", ch

    def frame(self):
        start = time.perf_counter()
        cols, rows, px, py = self.term.size()
        text_rows = max(1, rows - 1)
        self.cur = min(self.cur, text_rows - 1)
        out = ["\x1b[H"]
        last = None
        for y in range(text_rows):
            cells = self.lines[y % len(self.lines)]
            d = self.dist(y)
            x = 0
            for ch, col in cells:
                w = width(ch)
                if x + w > cols:
                    break
                fg, bg, c = self.cell(x, y, d, ch, col)
                if (fg, bg) != last:
                    out.append(f"\x1b[0;{fg};{bg}m")
                    last = (fg, bg)
                out.append(c)
                x += w
            while x < cols:
                fg, bg, c = self.cell(x, y, d, " ", self.term.palette["fg"])
                if (fg, bg) != last:
                    out.append(f"\x1b[0;{fg};{bg}m")
                    last = (fg, bg)
                out.append(c)
                x += 1
            out.append("\x1b[0m")
            last = None
            if y < text_rows - 1:
                out.append("\r\n")
        text = "".join(out)
        if self.skip and text == self.last_text:
            out = []
        else:
            out = [text]
        self.last_text = text
        note = ""
        if self.style == 6:
            if self.term.kitty:
                out.append(self.overlay(cols, text_rows))
            else:
                note = "  ※ この端末では画像を重ねられない"
        elif self.overlay_on:
            out.append("\x1b_Ga=d,d=I,i=77,q=2\x1b\\\x1b_Ga=d,d=I,i=78,q=2\x1b\\")
            self.overlay_on = False
        status = (f" {self.style}: {NAMES[self.style]}{note}   1-6 見た目  j/k 動かす  "
                  f"space {'止める' if self.moving else '流す'}  r ×{self.res}  "
                  f"s 同期{'○' if self.sync else '×'} d 2枚{'○' if self.double else '×'} "
                  f"t 省く{'○' if self.skip else '×'}  q 終わる  "
                  f"{self.last_ms:.0f}ms {self.last_kb:.0f}KB")
        out.append(f"\x1b[{rows};1H\x1b[0;7m{fit(status, cols)}\x1b[0m")
        data = "".join(out)
        if self.sync:
            data = "\x1b[?2026h" + data + "\x1b[?2026l"
        self.term.write(data)
        self.last_ms = (time.perf_counter() - start) * 1000
        self.last_kb = len(data.encode()) / 1024

    def overlay(self, cols, text_rows):
        """Kitty の画像の方式で、半透明の霧の画像を文字の上（z=1）に重ねる。"""
        gw, gh = cols, text_rows * 2
        coarse = []
        for gy in range(gh):
            line = (gy + 0.5) / 2
            lo, hi = self.cur - self.reach, self.cur + self.reach + 1
            df = lo - line if line < lo else line - hi if line > hi else 0.0
            ad = 0.0 if df <= 0 else smooth(df / 1.5) * min(1.0, 0.5 + 0.1 * df)
            row = []
            for gx in range(gw):
                if ad == 0:
                    row.append(0.0)
                    continue
                n = fbm(gx, gy, self.t)
                row.append(clamp(ad * (0.7 + (n - 0.5) * 1.2)) * 0.8)
            coarse.append(row)
        k = self.res
        w, h = gw * k, gh * k
        fr, fg, fb = self.term.fog
        px = bytearray(w * h * 4)
        i = 0
        for yy in range(h):
            sy = (yy + 0.5) / k - 0.5
            y0 = max(0, min(gh - 1, int(math.floor(sy))))
            y1 = min(gh - 1, y0 + 1)
            ty = clamp(sy - y0)
            r0, r1 = coarse[y0], coarse[y1]
            for xx in range(w):
                sx = (xx + 0.5) / k - 0.5
                x0 = max(0, min(gw - 1, int(math.floor(sx))))
                x1 = min(gw - 1, x0 + 1)
                tx = clamp(sx - x0)
                a = (r0[x0] * (1 - tx) + r0[x1] * tx) * (1 - ty) + (r1[x0] * (1 - tx) + r1[x1] * tx) * ty
                px[i] = fr
                px[i + 1] = fg
                px[i + 2] = fb
                px[i + 3] = int(a * 255)
                i += 4
        payload = base64.standard_b64encode(zlib.compress(bytes(px), 3)).decode()
        parts = [payload[j:j + 4096] for j in range(0, len(payload), 4096)] or [""]
        out = ["\x1b[H"]
        if self.double:
            # 新しい id に送るだけ送り（a=t）、置いてから、古い方を消す。
            old, new = self.img, 78 if self.img == 77 else 77
            for j, chunk in enumerate(parts):
                more = 1 if j < len(parts) - 1 else 0
                if j == 0:
                    out.append(f"\x1b_Ga=t,f=32,o=z,s={w},v={h},i={new},q=2,m={more};{chunk}\x1b\\")
                else:
                    out.append(f"\x1b_Gm={more};{chunk}\x1b\\")
            out.append(f"\x1b_Ga=p,i={new},p=1,c={cols},r={text_rows},z=1,C=1,q=2\x1b\\")
            out.append(f"\x1b_Ga=d,d=I,i={old},q=2\x1b\\")
            self.img = new
        else:
            for j, chunk in enumerate(parts):
                more = 1 if j < len(parts) - 1 else 0
                if j == 0:
                    out.append(f"\x1b_Ga=T,f=32,o=z,s={w},v={h},i={self.img},p=1,c={cols},r={text_rows},"
                               f"z=1,C=1,q=2,m={more};{chunk}\x1b\\")
                else:
                    out.append(f"\x1b_Gm={more};{chunk}\x1b\\")
        self.overlay_on = True
        return "".join(out)

    def key(self, k):
        if k in "123456":
            self.style = int(k)
        elif k == "j":
            self.cur += 1
        elif k == "k":
            self.cur = max(0, self.cur - 1)
        elif k == " ":
            self.moving = not self.moving
        elif k == "r":
            self.res = {1: 2, 2: 4, 4: 1}[self.res]
        elif k == "s":
            self.sync = not self.sync
        elif k == "d":
            self.double = not self.double
            self.term.write("\x1b_Ga=d,d=I,i=77,q=2\x1b\\\x1b_Ga=d,d=I,i=78,q=2\x1b\\")
        elif k == "t":
            self.skip = not self.skip
        elif k == "q":
            return False
        return True


def main():
    term = Term()
    demo = Demo(term)
    period = 1 / 12
    try:
        prev = time.time()
        while True:
            demo.frame()
            r, _, _ = select.select([term.fd], [], [], period)
            if r:
                for k in os.read(term.fd, 64).decode(errors="ignore"):
                    if not demo.key(k):
                        return
            now = time.time()
            if demo.moving:
                demo.t += now - prev
            prev = now
    finally:
        term.close()


if __name__ == "__main__":
    main()
