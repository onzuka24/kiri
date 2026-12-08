"""Differential test: run the same keys on the same text in Neovim, Vim and kiri.

usage: python3 tools/vim_compat.py [-j N] [--vim vim] [--nvim nvim] target/release/kiri

Neovim is the reference (where Vim and Neovim differ, kiri follows Neovim; see
CLAUDE.md). It runs as `nvim --embed` and gets the keys through `nvim_input`,
i.e. as typed keys, so undo blocks and failing motions behave as in
interactive use (unlike `:normal`). kiri runs as `kiri --embed`. Compared with Neovim: the
written file (byte for byte), the cursor and the registers (`"`, 0-9, -, a-z).

The exit status is 1 when kiri differs from Neovim on a case not in KNOWN, or
when a KNOWN case starts to match (so that the list stays accurate).

Vim is run for reference only, through `:exe "norm ..."` (it has no input API
without a terminal), and only its written file is compared. `:normal` makes
all changes one undo block and stops at a failing motion, so Vim can differ
from Neovim for that reason alone.
"""
import argparse, concurrent.futures, json, os, re, shutil, subprocess, sys, tempfile

from nvim_rpc import Nvim

CODE = "fn main() {\n    let x = foo(a, b);\n    if x > 1 {\n        bar(\"hi there\", 'c');\n    }\n}\n"
INDENTED = "aaaa bbbb cccc\n      dddd eeee\n  ffff gggg hhhh\n        iiii\njjjj kkkk\n"
NUMBERED = "".join(f"line {i}\n" for i in range(1, 16))
LONG = ("alpha beta gamma delta " * 8).strip() + "\nshort\n" + "a" + "あいうえお" * 20 + "\nend\n"
HUNDRED = "".join(f"{i}\n" for i in range(1, 101))
TALL = "".join(f"{i} " + ("word " * (8 + 30 * (i % 3 == 0))).strip() + "\n" for i in range(40))
BLK = "abcdefgh\nab\tcdefg\nあいうえお\nxy\n0123456789\n"
ASC = "abcdefghijkl\n" * 4
FMT = ("one two three four five six seven eight nine ten eleven twelve\nthirteen fourteen.  fifteen\n\n"
       "    indented para alpha beta gamma delta epsilon zeta eta theta\n  second line with other indent iota kappa\n   \n"
       "// comment one two three four five six seven eight nine ten\n// comment eleven twelve\n"
       "# hash one two three four five six seven eight nine ten eleven\n> quoted one two three four five six seven eight nine ten\n"
       "> > nested quote one two three four five six seven eight\n- item one two three four five six seven eight nine ten eleven\n"
       "- item two\naverylongwordthatdoesnotfitanywhereatall short words here\n"
       "日本語の文章はスペースがないので折り返されないはずですがどうでしょうか確認します\nlast (paren\n) close\n")
RUSTC = ("/// doc one two three four five six seven\n/// doc eight\n// line one two three four five six\n"
         "    //! inner one two three four five six\nplain after\n\nfn x() {} // trailing comment\n// next one two\n")
PYC = "# one two three four five six seven eight\n#no blank one two three four\n- item one two three four five six\nplain\n\n#  wide gap one two three\n"
PROSE = "The quick brown fox jumps over the lazy dog.\nfoo.bar(baz) + qux\n\n  indented line here\nlast line\n"
CASES = [
  (PROSE, "dw"), (PROSE, "3dw"), (PROSE, "d2w"), (PROSE, "wwdw"), (PROSE, "$dw"), (PROSE, "dW"), (PROSE, "jdW"),
  (PROSE, "de"), (PROSE, "dE"), (PROSE, "wdb"), (PROSE, "$db"), (PROSE, "dd"), (PROSE, "3dd"), (PROSE, "Gdd"), (PROSE, "jjdd"),
  (PROSE, "dj"), (PROSE, "Gdk"), (PROSE, "dG"), (PROSE, "jdgg"), (PROSE, "d$"), (PROSE, "wD"), (PROSE, "d0"), (PROSE, "wwd^"),
  (PROSE, "x"), (PROSE, "5x"), (PROSE, "$x"), (PROSE, "wX"), (PROSE, "dfo"), (PROSE, "dto"), (PROSE, "$dFo"), (PROSE, "$dTo"),
  (PROSE, "fod;"), (PROSE, "d}"), (PROSE, "jd}"), (PROSE, "Gd{"), (PROSE, "jjjd{"), (PROSE, "cwXX<Esc>"), (PROSE, "c2wXX<Esc>"),
  (PROSE, "ceY<Esc>"), (PROSE, "ccnew<Esc>"), (PROSE, "jjjccnew<Esc>"), (PROSE, "C!<Esc>"), (PROSE, "s#<Esc>"), (PROSE, "jS*<Esc>"),
  (PROSE, "yyp"), (PROSE, "yyP"), (PROSE, "y2jGp"), (PROSE, "ywP"), (PROSE, "yw$p"), (PROSE, "ddp"), (PROSE, "xp"), (PROSE, "deep"),
  (PROSE, "\"ayy\"byyj\"ap\"bp"), (PROSE, "\"ayiwj\"Ayiw\"aP"), (PROSE, "J"), (PROSE, "3J"), (PROSE, "jjJ"), (PROSE, "gJ"),
  (PROSE, "u"), (PROSE, "ddu"), (PROSE, "dddduu"), (PROSE, "dddduu<C-r>"), (PROSE, "dw.."), (PROSE, "dd."), (PROSE, "x3."),
  (PROSE, "ifoo<Esc>j."), (PROSE, "Abar<Esc>jj."), (PROSE, "ofoo<Esc>"), (PROSE, "Ofoo<Esc>"), (PROSE, "3ofoo<Esc>"), (PROSE, "3ifoo <Esc>"),
  (PROSE, "jjjofoo<Esc>"), (PROSE, "~"), (PROSE, "5~"), (PROSE, "g~~"), (PROSE, "gUw"), (PROSE, "guu"), (PROSE, "gUiw"), (PROSE, "3rx"),
  (PROSE, "r<CR>"), (PROSE, "Rabc<Esc>"), (PROSE, "Rabc<BS><Esc>"), (PROSE, ">>"), (PROSE, "3>>"), (PROSE, "jjj<<"), (PROSE, ">j"),
  (PROSE, "vlld"), (PROSE, "vjd"), (PROSE, "Vjd"), (PROSE, "wviwd"), (PROSE, "vawy$p"), (PROSE, "Vjy"), (PROSE, "VjJ"), (PROSE, "veU"),
  (PROSE, "vjjr-"), (PROSE, "wvec!<Esc>"), (PROSE, "Vj>"), (PROSE, "yiwwviwp"), (PROSE, "vjo<Esc>x"), (PROSE, "jvip<Esc>x"),
  (PROSE, "diw"), (PROSE, "daw"), (PROSE, "wwdaw"), (PROSE, "$daw"), (PROSE, "jdiW"), (PROSE, "jdaW"), (PROSE, "dip"), (PROSE, "dap"), (PROSE, "jjdap"),
  (PROSE, "jfzdi("), (PROSE, "jfzda("), (PROSE, "jci(X<Esc>"), (PROSE, "Gyipggp"),
  (CODE, "jf(di("), (CODE, "jf(da("), (CODE, "jfbci(Z<Esc>"), (CODE, "jjjf\"di\""), (CODE, "jjjf\"da\""), (CODE, "jjjfhci\"yo<Esc>"),
  (CODE, "jjjf'di'"), (CODE, "di{"), (CODE, "jjdi{"), (CODE, "jjda{"), (CODE, "jjci{x<Esc>"), (CODE, "jjjd2i{"), (CODE, "%x"), (CODE, "jf(%x"),
  (CODE, "jjjdi("), (CODE, "jjj>i{"), (CODE, "jj$d%"), (CODE, "*x"), (CODE, "jw#x"), (CODE, "/bar<CR>x"), (CODE, "G?let<CR>dw"),
  (CODE, "/x<CR>nx"), (CODE, "/x<CR>NNx"), (CODE, "d/foo<CR>"), (CODE, "jwyiw/<C-r>\"<CR>x"), (CODE, "jjmajjd'a"), (CODE, "jjmaggd`a"),
  (CODE, ":%s/x/YY/g<CR>"), (CODE, ":2,3s/ /_/g<CR>"), (CODE, ":s/fn/FN/<CR>"), (CODE, ":%s/\\(\\w\\+\\)(/[\\1](/<CR>"), (CODE, ":2d<CR>"),
  (CODE, ":2,4d<CR>"), (CODE, ":$d<CR>"), (CODE, ":2,3y<CR>Gp"), (CODE, ":1t$<CR>"), (CODE, ":1m$<CR>"), (CODE, ":2,3m0<CR>"), (CODE, ":2,3>"),
  (CODE, ":%j<CR>"), (CODE, ":2,3j!<CR>"), (CODE, ":%norm Ax<CR>"), (CODE, ":2,3norm I//<CR>"), (CODE, ":sort<CR>"), (CODE, ":%sort!<CR>"),
  (CODE, ":3<CR>dd"), (CODE, ":/bar/d<CR>"), (CODE, ":.,+2d<CR>"), (CODE, "jjVj:s/^/#/<CR>"),
  ("a 41 b -3\n", "<C-a>"), ("a 41 b -3\n", "5<C-a>w<C-x>"), ("a 41 b -3\n", "fb<C-a>"), ("x 9\n", "10<C-x>"),
  ("abc\n", "a<CR>x<Esc>"), ("    abc\n", "A<CR>x<Esc>"), ("    abc\n", "o<Esc>"), ("abc def\n", "A<C-w>x<Esc>"), ("abc def\n", "A<C-u>x<Esc>"),
  ("    abc\n", "A<C-u>x<Esc>"), ("abc\n", "ix<BS><BS>y<Esc>"), ("a\nb\n", "jI<BS>x<Esc>"), ("abc\n", "ifoo<C-r>\"<Esc>"),
  ("one\ntwo\n", "yyjA <C-r>0<Esc>"), ("x\n", "5i-<Esc>"), ("x\n", "2Oab<Esc>"),
  ("日本語のテキストです\n", "dw"), ("日本語のテキストです\n", "wdw"), ("日本語のテキストです\n", "3x"), ("日本語のテキストです\n", "$x"),
  ("日本語 テキスト\n", "wcw英語<Esc>"), ("日本語のテキスト。次の文\n", "f。D"), ("アイウ\nえお\n", "lj"),
  ("", "ihello<Esc>"), ("", "dd"), ("", "p"), ("a\n", "ddp"), ("\n", "x"), ("\n\n\n", "dd"), ("a\nb\n", "dG"), ("a\nb\n", "dGu"),
  ("a\tb\n", "fbi<Tab>x<Esc>"), ("abc", "x"), ("a\r\nb\r\n", "jAx<Esc>"),
  (CODE, "d2/x<CR>"), (CODE, "jj$d?let<CR>"), (CODE, "c/if<CR>Z<Esc>"), (CODE, "d/b<CR>j."), (CODE, "jy/;<CR>Gp"),
  (CODE, ":%s/\\v(\\w+)\\(/<\\1>(/g<CR>"), (CODE, ":%s/\\<x\\>/X/g<CR>"), (CODE, ":%s/[()]//g<CR>"), (CODE, ":%s/ \\+/ /g<CR>"),
  (CODE, ":%s/^\\s*//<CR>"), (CODE, ":%s/;$/;;/<CR>"), (CODE, ":%s/a\\|b/_/g<CR>"), (CODE, ":%s/o\\{2}/0/g<CR>"), (CODE, ":%s/\\d/#/g<CR>"),
  (CODE, ":%s/\\(\\w\\+\\) \\(\\w\\+\\)/\\2 \\1/<CR>"), (CODE, ":%s/x/&&/g<CR>"), (CODE, ":%s/i/\\r/<CR>"), (CODE, ":g/x/d<CR>"),
  (CODE, "jjjvi(d"), (CODE, "jjvi{d"), (CODE, "jjjyi(P"), (CODE, "jjyi{Gp"), (CODE, "jjjci'z<Esc>"), (CODE, "jjjca(<Esc>"),
  (PROSE, "/fox<CR>cwcat<Esc>"), (PROSE, "/o<CR>3nx"), (PROSE, "G?o<CR>x"), (PROSE, "wd*"), (PROSE, "vjjdu"), (PROSE, "jjjVkd"),
  (PROSE, "Vjyjjp"), (PROSE, "jvj~"), (PROSE, "yyVp"), (PROSE, "ywwvep"), (PROSE, "jjjjgUU"), (PROSE, "3gUU"), (PROSE, "dd..u"),
  (PROSE, "wcw<C-r>-<Esc>"), (PROSE, "A!<Esc>j0."), (PROSE, "ylvp"), (PROSE, "xu.u"), (PROSE, "jjjjjjdd"), (PROSE, "99j"),
  # Windows: the text is shared, cursors are per window, and a window keeps
  # its place when lines change elsewhere (`wq` closes one window, then `qa!`).
  (PROSE, "<C-w>sdd<C-w>jp"), (PROSE, "<C-w>vGdd<C-w>lp"), (PROSE, "j<C-w>s<C-w>jx<C-w>kx"),
  (CODE, "<C-w>n<C-w>jdd"), (PROSE, ":sp<CR>:q<CR>dd"), (PROSE, "<C-w>sGk<C-w>jggdd<C-w>kx"),
  (PROSE, "<C-w>sGkyy<C-w>jggP<C-w>kx"), (PROSE, "Gdd<C-w>s<C-w>ju"), (PROSE, "<C-w>s<C-w>oGdd"),
  (CODE, "<C-w>vjjdd<C-w>pp"), (PROSE, ":vs<CR>G<C-w>lGdd<C-w>hx"), (CODE, "jj<C-w>sGdk<C-w>jx"),
  (PROSE, "<C-w>sjjJ<C-w>jjjjx"), (CODE, "<C-w>s:new<CR>:q<CR><C-w>jGdd"),
  (PROSE, "jj<C-w>s<C-w>jdd<C-w>kx"), (CODE, "jjj<C-w>s<C-w>jk3dd<C-w>kx"), (PROSE, "j$<C-w>s<C-w>jkJ<C-w>kx"),
  (CODE, "jjw<C-w>s<C-w>jkwd}<C-w>kx"), (CODE, "jjj<C-w>sgg<C-w>jdG<C-w>kx"), (PROSE, "G<C-w>s<C-w>jggyGP<C-w>kx"),
  # 'nostartofline' (Neovim's default): from column 10, these keep the column
  # (or go to the first non-blank, for `:d` and exclusive motions made linewise).
  *[(INDENTED, k) for k in ["wwjdd", "ww3dd", "wwdj", "$jdd", "wwjddj", "ww>>", "wwj>j", "wwG", "wwGk", "wwgg",
                            "wwH", "wwM", "wwL", "ww:3<CR>", "ww:4<CR>j", "ww:2,3m0<CR>", "ww:3t0<CR>", "ww:3d<CR>",
                            "wwjj:d<CR>", "jjjwwd{", "wwVjd", "ww:3,4>><CR>", "$2jx"]],
  # Cursor after put / undo / join / sort, and registers (#21).
  *[(INDENTED, k) for k in ["yiwwviwp", "yywviwp", "yiwjVp", "ywwvjp", "wwyiwjjviwP", "wwjddu", "wwjddjju", "wwjxu",
                            "jjwwvjjdu", "wwdd<C-r>", "wwjddu<C-r>", "Gwwkkddggu", "ww3ddu", "ww:2,3j<CR>", "ww:2,4j!<CR>",
                            "wwjJ", "ww3J", "ww:2,4sort<CR>", "ww:2,4sort!<CR>", "v$d", "wvj$d", "wv$y", "jv$hd",
                            "vllllllllllllllllld", "v$jd", "v$<Esc>x", "jv$y", "Vll$d", "wwviwPu", "jjvipd"]],
  *[(CODE, k) for k in ["jjvi{y", "jjdi{", "jjjvi{d", "jjva{d", "jjvi{>", "jjvi{<Esc>x"]],
  *[(NUMBERED, k) for k in [":g/[13579]$/d<CR>", ":g/1/d<CR>", "dd:g/0$/d<CR>", "yy:g/line/d<CR>"]],
  ("", "x"), ("", "cwab<Esc>"), ("", "dw"),
  # Ex addresses (`;`, patterns becoming the last search) and `q` after a count.
  *[(NUMBERED, k) for k in [":3;+1d<CR>", ":2;/1/d<CR>", ":/line 5/<CR>nx", ":?line 1?<CR>Nx", ":4<CR>://<CR>x",
                            "2qaxjq@a", "\"bqcddq@c"]],
  # Empty line: `s`, `cl`, `ch`, `cw` start inserting, `dl` does nothing (found by tests/fuzz.rs).
  *[("ab\n\ncd\n", k) for k in ["jsX<Esc>", "jclX<Esc>", "jchX<Esc>", "jcwX<Esc>", "jdlX", "jdlp", "j2sX<Esc>", "jVkc<Esc>j.", "sX<Esc>jVc<Esc>j."]],
  # `.` after a Visual change: the same amount of text from the cursor (`:h visual-repeat`).
  *[(INDENTED, k) for k in ["vlld.", "wvjd.", "Vj>j.", "wvllcAB<Esc>w.", "vlr*w.", "VjJj.", "wv~w.", "wvjlU.", "ww<C-v><Esc>vjlx."]],
  # 'wrap' (80 columns, no numbers): screen-row motions (#3).
  *[(LONG, ":set nonu<CR>" + k) for k in ["gjx", "wgjx", "2gjx", "gjgkx", "jgkx", "g$x", "gjg0x", "gjg$x", "$gkx", "$gjx",
                                          "dgj", "gjdg0", "gjdg$", "4gjx", "jjgjx", "jjgjgjx", "jj$gkx", "Ggkx", "jj3gkx"]],
  *[(LONG, ":set nonu nowrap<CR>" + k) for k in ["g$x", "gjx", "jjgkx"]],
  # Visual block (#4): tabs and double-width chars cut by the block, short lines.
  *[(BLK, "lll<C-v>jjjjl" + k) for k in ["d", "y", "yGp", "yggP", "IXY<Esc>", "AXY<Esc>", "cZ<Esc>", "rZ", ">", "U", "x",
                                         "D", "C!<Esc>", "X", "Y", "J", "<lt>", "$AXY<Esc>", "$d", "$y", "o<Esc>x", "Od"]],
  *[(BLK, k) for k in ["l<C-v>jjjjOd", "<C-v>jjjjIZ<Esc>", "j$<C-v>jAZ<Esc>", "jl<C-v>jjd", "jll<C-v>jjy$p"]],
  *[(ASC, "lll<C-v>jl" + k) for k in ["d.", "d<Esc>jj.", "lld0.", "rZw.", "IX<Esc>j.", "AY<Esc>w.", "cQ<Esc>jj.",
                                      "y<Esc>gvd", "<Esc>gv$d", "o<Esc>x", "Oy", "3>", "~", "y$p", "yP", "y2p", "jjjd",
                                      "$d", "<Esc>vgvd", "vd"]],
  # gq / gw (#5): 'textwidth', indent, blank lines, comment leaders, list items.
  *[(FMT, ":set tw=30<CR>" + k) for k in ["gqG", "gqq", "gqap", "wgww", "wwwgwap", "jgqj", "3gqq", "Vjgq", "Gkgqj", "6Ggqj",
                                          "4Ggqap", "gqip}j.", "gwip", "<C-v>jjgq", "9Ggqj", "10Ggqj", "12Ggq2j", "gqGu",
                                          "gqgq", "wgwgw", "jjjgww", "Gkkgqip", "4Gwwgwj", "gqGgg"]],
  *[(FMT, k) for k in [":set noai tw=30<CR>4Ggqap", ":set nonu<CR>gqG", ":set tw=12<CR>gqG"]],
  # Comment leaders by file type (third item: the file extension).
  *[(RUSTC, ":set tw=24<CR>" + k, "rs") for k in ["gqG", "gqap", "4Ggqap", "Ggqk", "jgwap"]],
  *[(PYC, ":set tw=24<CR>" + k, "py") for k in ["gqG", "gqap", "Ggqap"]],
  # The undo tree (#6): after x, x, u, dd, x the states are 0-1-2 and 1-3-4.
  *[("abcdef\nsecond line\nthird\n", "xxujddk$x" + k) for k in [
      "g-", "g-g-", "g-g-g-", "g-g-g-g-", "5g-", "g-g-g+", "g-g-<C-r>", "g-g-u", "g-g-uu<C-r>", "g-g-g-<C-r><C-r>", ":undo 0<CR>",
      ":undo 2<CR>", ":undo 2<CR>u", ":undo 2<CR><C-r>", ":undo 3<CR>", ":undo 9<CR>", ":earlier 2<CR>", ":earlier 2<CR>:later 1<CR>",
      ":earlier 10<CR>", ":later 5<CR>", "uu", "uuu", "uuu<C-r><C-r><C-r>", "u3g-", "2g-g+", ":undo 2<CR>ix<Esc>g-", "uuug+g+g+g+",
      ":earlier 1f<CR>", ":later 1f<CR>", "g-g-ix<Esc>g-g-g+g+g+", ":undo 1<CR>ddg-g-u<C-r>", "uuuu<C-r>g+", ":ea 3<CR>:lat 2<CR>x"]],
  # H, M, L and zz / zt / zb count screen rows with 'wrap'.
  *[(TALL, ":set nonu so=0<CR>" + k) for k in ["Lx", "Mx", "Hx", "GHx", "GMx", "20jztHx", "20jzbLx", "20jzzHx", "20jzzLx",
                                                "20jzzMx", "<C-e>Hx", "3<C-e>Lx", "G<C-y>Lx", "20Gzt<C-y>Hx"]],
  # 'scrollbind' (#15): the other window scrolls as many lines, its cursor in view.
  *[(HUNDRED, ":set so=0 scb<CR>:vsplit<CR>" + k) for k in ["5<C-e><C-w>wx", "G<C-w>wx", "5<C-e><C-w>w2<C-y><C-w>wx", "<C-d><C-w>wx",
                                                              ":set so=3<CR>5<C-e><C-w>wx", ":set so=3<CR>25G<C-w>wx", ":setlocal noscb<CR>G<C-w>wx",
                                                              ":vnew<CR>i1<CR>2<CR>3<Esc><C-w>w30<C-e><C-w>w<C-w>wx"]],
  # A count on the last line fails for doubled operators (#46); elsewhere it stops at the end.
  *[("one two\nthree four\nfive six\n", k) for k in ["G3>>", "G2>>", "G3dd", "G3gUU", "G2yyp", "G3ccx<Esc>", "G2<<", "G3g~~",
                                                     "j3>>", "j3dd", "j5dd", "Gdd", "G3dd.", "G3ddx", "G1dd"]],
  # ge fails on the first character of the buffer (#46).
  *[("one two\nthree four\nfive six\n", k) for k in ["dge", "dgex", "wdge", "lldge", "gex", "wd2ge", "wd3ge", "w3gex", "jdge", "dgE", "w3gEx"]],
  # After a change in Visual mode, `u` puts the cursor at the start of the text changed (#46).
  *[("one two\nthree four\nfive six\n", k) for k in ["wviwdu", "wvbdu", "jllVdu", "jllVkdu", "jllVjdu", "kllVjdu", "wvjdu", "lvjJu", "wvlrxu", "wvj>u", "jwvkyjviwpu"]],
  # Visual put with an empty register still deletes the selection (#46).
  *[("one two\nthree four\nfive six\n", k) for k in ["vp", "vpx", "lvlp", "Vp", "\"avp", "vyjvp", "vP", "vPx", "jVjpx", "<C-v>jlpx", "vlp.", "vlP.", "lvjpu", "wviwpu", "wvePu", "jllVkpu", "jllVpu"]],
  # `^` on a line of only blanks goes to the last blank (#46).
  *[("abc\n   \nxyz\n", k) for k in ["jd^", "jld^", "j$d^", "j^x", "j0^x", "jc^z<Esc>", "jy^P", "jv^d", "j^", "j$^"]],
  # Leaving Insert mode keeps blanks that were already on the line; only indent it put itself goes (#46).
  *[("abc\n   \nxyz\n", k) for k in ["jA<Esc>", "jI<Esc>", "jA<Esc>x", "jI<Esc>x", "ja<Esc>x", "jAx<Esc>", "jix<Esc>", "jo<Esc>",
                                    "jo<Esc>x", "jO<Esc>x", "jcc<Esc>", "jcc<Esc>x", "j3o<Esc>", "jA<Esc>.x"]],
  # i{ / a{ outside a block use the next block after the cursor, also on later lines (#46).
  *[("The (quick) brown 12 fox.\n\nx\n   \n  two \"words\" {here}\nlast 7\n", k) for k in [
      "di{", "jdi{", "4Gdi{", "ci{z<Esc>", "jyi{", "4Gdi(", "di(", "da{", "jda{", "jca{z<Esc>", "jdi[", "jdi<", "Gdi{", "5G$di{", "4Ggqi{", "jgwa{"]],
  *[("a\nb [x] <y> (z) {w}\n[p]\n", k) for k in [
      "di[", "da[", "di<", "da<", "di(", "da(", "di{", "da{", "jwwwwdi[", "jwwwwdi<", "jwwwwdi(", "jwwwwda[", "yi[P", "d2i["]],
  # `aw` on an empty line takes the line break and the next word, or the empty lines after it (#46).
  *[("one two\n\nthree four\n\n\nfive\n", k) for k in [
      "jdaw", "jvawd", "jdaW", "jyaw", "jcawz<Esc>", "jdawx", "jjjdaw", "jjjjdaw", "jdiw", "jviwd", "jyawP", "jjjyawP",
      "jjjjyawP", "jdaw.", "jjjcawz<Esc>", "jjjjcawz<Esc>", "jjjvawd", "jjjjvawd", "jvawy"]],
  *[("a\n\n   b c\n\n", k) for k in ["jdaw", "jyawP", "jjjdaw", "jjjyaw"]],
  # `w` stops at an empty line but not at a line of only blanks, for `d` and `c` (#46).
  *[("The (quick) brown 12 fox.\n\nx\n   \n  two \"words\" {here}\nlast 7\n", k) for k in [
      "jjdw", "jd2w", "jjd2w", "3jd2w", "3jd3w", "jd5w", "jc2wz<Esc>", "jjc2wz<Esc>", "3jc2wz<Esc>", "3jdw", "3jcwz<Esc>",
      "jjdW", "jd2W", "jjd3w", "3jd2W", "4jdw", "jjcwz<Esc>", "jdw", "jcwz<Esc>", "jd3w", "$d2w", "$dw", "$c2wz<Esc>"]],
  # A change that changed nothing is still an undo step: `u` right after it undoes nothing (#46).
  # Not so for a failed command (`r` past the end, `J` on the last line, `~` on an empty line) or `D` / `diw` on an empty line.
  *[("one two\n\nthree four\n\n\nfive\n", k) for k in [
      "jxu", "jXu", "jdlu", "jx.u", "dwjxu", "ixx<Esc>jxu", "ixx<Esc>jxuu", "ixx<Esc>jXu", "ixx<Esc>jdlu", "ixx<Esc>jx.u",
      "ixx<Esc>jx.uu", "ixx<Esc>0Xu", "ixx<Esc>jdhu", "ixx<Esc>jrxu", "ixx<Esc>5rxu", "ixx<Esc>GJu", "ixx<Esc>jdiwu",
      "ixx<Esc>j~u", "ixx<Esc>j<C-a>u", "ixx<Esc><C-a>u", "ixx<Esc>j>>u", "ixx<Esc>j<<u", "ixx<Esc>jgUiwu", "ixx<Esc>jg~~u",
      "ixx<Esc>jgqqu", "ixx<Esc>jgccu", "ixx<Esc>jcl<Esc>u", "ixx<Esc>jclz<Esc>u", "ixx<Esc>jC<Esc>u", "ixx<Esc>jDu",
      "ixx<Esc>ji<Esc>u", "ixx<Esc>jA<Esc>u", "ixx<Esc>:s/zz/y/<CR>u", "ixx<Esc>j:s/^//<CR>u", "ixx<Esc>jpu", "ixx<Esc>j3xu",
      "ixx<Esc>jd0u", "ixx<Esc>jd$u", "ixx<Esc>j\"_xu", "ixx<Esc>jv~u", "ixx<Esc>jvrxu", "ixx<Esc>jv>u", "ixx<Esc>jvgqu",
      "ixx<Esc>jvgcu", "ixx<Esc>j<C-v>~u", "ixx<Esc>jg??u", "ixx<Esc>j:><CR>u", "ixx<Esc>j:norm x<CR>u",
      "ixx<Esc>jxu<C-r>", "ixx<Esc>jxu<C-r>u", "ixx<Esc>jxuix<Esc>u", "ixx<Esc>jxg-", "ixx<Esc>jxg-g-", "ixx<Esc>jxg-g+g+",
      "ixx<Esc>jx:undo 1<CR>", "ixx<Esc>jx:earlier 1<CR>", "ixx<Esc>jxix<Esc>g-g-", "ixx<Esc>jxix<Esc>:earlier 2<CR>",
      "ixx<Esc>jxix<Esc>uu", "ixx<Esc>jxix<Esc>uuu", "ixx<Esc>jxix<Esc>:undo 2<CR>u", "ixx<Esc>jxix<Esc>uu:later 1<CR>"]],
  # The jump list (CTRL-O / CTRL-I), what counts as a jump, and marks that follow the edits (#28).
  *[(NUMBERED, k) for k in [
      "5GG3G<C-o>x", "5GG3G<C-o><C-o>x", "5GG3G<C-o><C-o><Tab>x", "5GG3G3<C-o>x", "5GG3G<C-o>9<Tab>x", "<C-o>x", "<Tab>x",
      "5Gll10G2<C-o>x", "5GG3G<C-o>''x", "5GG5G3G<C-o>x", "5GG3G<C-o><C-o>7G<C-o>x", "5GG3G<C-o><C-o>7G<C-o><C-o>x",
      "3G:5<CR>''x", "3G:5<CR>``x", "3Gm'5G''x", "3Gm`5G<C-o>x", "5GG:clearjumps<CR><C-o>x", "5G10G<C-o>dd<C-o>x",
      "/line 9<CR>nn<C-o><C-o>x", "*<C-o>x", "5Gllgg:4,6d<CR><C-o>x", "5Gllgg:4,6d<CR>``x", "5Gll3Gj:4,6d<CR>''x",
      "3G:%s/line 8/x/<CR>''x", "3G:5s/zzz/x/<CR>''x", "3G:g/line [79]/s/l/L/<CR>''x", "3G:g/line [79]/d<CR>''x",
      "3G:g/line [79]/normal G<CR><C-o>x", "3G:5><CR>''x", "3G:5m8<CR>''x", "3G:5t8<CR>''x", "5GddG<C-o>x",
      "5Gmagg2dd'ax", "5Gmagg:2d<CR>'ax", "5Gllmagg:2,3d<CR>`ax", "5Gmadd'ax", "5Gmadd`ax", "5GmAdd'Ax", "5GmA:5d<CR>`Ax",
      "5Gmagg2O<Esc>'ax", "5Glllmakdd`ax", "5GllmajkJ`ax", "5Gllmau`ax", "5Gmaddu'ax", "5Gmaggdd:5d<CR>uu'ax",
      "5Gmaddu<C-r>'ax", "5GmaGo<Esc>u'ax", "5Gma3Gi<CR><Esc>'ax", "5Glllma0i<CR><Esc>`ax", "5Gllmai<CR><Esc>`ax",
      "5GmA10Gmagg:4,6d<CR>'Ax'ax", "3GmAjjmB'A'Bx", "3GmA:delm!<CR>'Ax", "3GmA:delm A<CR>'Ax",
      "5GmaO<Esc>'ax", "5Gmao<Esc>'ax", "5GmayyP'ax", "5Gmayyp'ax", "5GllmakJ`ax", "jj''x", "jj``x", "5GggdG''x"]],
  # The change list (g; g,, #40): where entries go, how they merge and follow the lines, and its errors.
  *[(NUMBERED, k) for k in [
      "g;x", "g,x", "3Gx7Gxggg;x", "3Gx7Gxggg;g;x", "3Gx7Gxgg2g;x", "3Gx7Gxgg9g;x", "3Gx7Gxggg;g;g;x", "3Gx7Gxggg,x",
      "3Gx7Gxggg;g,x", "3Gx7Gxgg2g;g,x", "3Gx7Gxgg2g;5g,x", "3Gdd7Gddggg;x", "3GddGddggg;x", "3GddGddggg;g;x", "Gddggg;g;x",
      "3Gox<Esc>ggg;x", "3GOx<Esc>ggg;x", "3Goabc<Esc>ggg;x", "3GA xyz<Esc>ggg;x", "3Gwcwnew<Esc>ggg;x", "3GA<CR>ab<Esc>ggg;x",
      "3GyyGpggg;x", "3GyyPggg;x", "5GyyGpggg;x", "3GJggg;x", "3G3>>ggg;x", ":4,6s/l/L/<CR>ggg;x", "3GxuGg;x",
      "3Gx7GxuGg;x", "3Gx7GxuGg;g;x", "3Gx7Gxu<C-r>ggg;x", "5Gx3Gddggg;x", "3Gx5Gx3Gdd9Gx4g;x", "5Gx3GOnew<Esc>Gg;g;x",
      "3Gllx$xggg;x", "3G$x0xggg;g;x", "3Gx5G.ggg;g;x", "3Gciwfoo<Esc>6G.ggg;g;x", "3Gihello<Esc>7G.ggg;x",
      "qa3Gxq5G@aggg;g;x", "3GVjdggg;x", "3Gvlldggg;x", "3Gxggdg;x", "3Gx5Gx7Gxgg3g;g,g,x", "3Gx5Gx7Gx5g,x"]],
  # Into other files: the case ends in the file it began with.
  *[(NUMBERED, k) for k in [
      "3G:e b.txt<CR><C-o>x", "3G:e b.txt<CR><C-o><Tab><C-o>x", "3G:e b.txt<CR>:e #<CR>x", "3G:e b.txt<CR>:bp<CR>x",
      "3G:e b.txt<CR>:e #<CR><C-o><C-o>x", "3GmA:e b.txt<CR>'Ax", "3GllmA:e b.txt<CR>`Ax", "3GmA:e b.txt<CR>'A<C-o><C-o>x",
      "4G:e b.txt<CR>:bd<CR><C-o>x", "5G:enew<CR><C-o>x", "3GmA:e b.txt<CR>d'A:e #<CR>x",
      "5G10G<C-w>s<C-o><C-w>w<C-o><C-o>x", "5G10G<C-w>v<C-o><C-o><C-w>wx",
      "3G:e b.txt<CR><C-^>x", "3G:e b.txt<CR>:b#<CR>x", "<C-^>x", ":e #<CR>x", "3G:e b.txt<CR><C-^><C-^><C-^>x",
      # `:b {name}`: the case's file is N-n.txt in Neovim and N-k.txt in kiri, so a wildcard names it.
      "3G:e b.txt<CR>:b -?.txt<CR>x", "3G:e b.txt<CR>:e ab.txt<CR>:b -?.txt<CR>x", "3G:e b.txt<CR>:b *-?.t?t<CR>x",
      "3G:e b.txt<CR>:b txt<CR>:b -?.txt<CR>x", "3G:e b.txt<CR>:b zz<CR>:b -?.txt<CR>x",
      "3G:e b.txt<CR>:b -?.TXT<CR>:b -?.txt<CR>x", "3G:b<CR>x", "3G:b %<CR>x"]],
  # `:delmarks`: a deleted mark fails as a motion, so the keys after it still run (#28).
  *[("one\ntwo\nthree\nfour\nfive\n", k) for k in [
      "jmajjmb:delmarks a<CR>'ax'bx", "jmajmbjmc:delm a-b<CR>'ax'cx'bx", "jmajmbjmc:delm a c<CR>'ax'bx'cx",
      "jmajmb:delm ab<CR>'ax'bx", "jmAjmb:delm!<CR>'bx'Ax", "jmajmb:delm b-a<CR>'ax'bx", "jmajmb:delm a,b<CR>'ax'bx",
      "jma:delm! a<CR>'ax", "jma:delm<CR>'ax", "jmajmB:delm A-Z<CR>'ax'Bx", "jmajjmz:delm a-y<CR>'zx'ax",
      "jma:delm a \" comment<CR>'ax", "jma:delm '<CR>'ax", "jmajmb:delm a-<CR>'ax'bx", "jma:delm 0-9 ^.[]<CR>'ax",
      "jvj<Esc>gg:delm <<CR>'<x'>x", "jvj<Esc>gg:delm ><CR>'>x'<x", "jvj<Esc>gg:delm <><CR>'<x'>x", "jmajdd:delma a<CR>'ax"]],
  # Quickfix (#16): a 'makeprg' with a fixed output about this file (`%`), with a line that is no error.
  *[(NUMBERED, r":set makeprg=printf\ '%:3:2:\ a\\nnoise\\n%:5:\ b\\n%:9:4:c\\n'<CR>" + k) for k in [
      ":silent make<CR>x", ":silent make<CR>:cnext<CR>x", ":silent make<CR>:cn<CR>:cn<CR>:cn<CR>x",
      ":silent make<CR>:clast<CR>:cprev<CR>x", ":silent make<CR>:cc 2<CR>x", ":silent make!<CR>x",
      ":silent make!<CR>:cc<CR>x", ":silent make!<CR>:3cc<CR>x", ":silent make<CR>:2cnext<CR>x",
      ":silent make<CR>:cnext<CR><C-o>x", ":silent make<CR><C-o>x", ":silent make<CR>:cfirst<CR>:cNext<CR>x",
      ":cnext<CR>x", ":silent make<CR>:copen<CR>jj<CR>x", ":silent make<CR>:copen<CR>:cclose<CR>x",
      ":setlocal makeprg=printf\\ '%:7:\\ x\\\\n'<CR>:silent make<CR>x"]],
]
# Mappings: the same kirirc is read by Neovim (`nvim --clean -u`) and kiri.
MAPRC = """\" a comment
let mapleader = " "
nnoremap U <C-r>
nnoremap H ^
vnoremap H ^
nnoremap J 10j
vnoremap J 10j
nnoremap K 10k
nnoremap L $
vnoremap L $
nnoremap <leader>d dd
nnoremap <Leader>D <Cmd>2d<CR>
nnoremap <silent> <leader>s :s/line/LINE/<CR>
nmap <leader>x <leader>dp
nnoremap <leader>dd ix<Esc>
nmap Q jQ
nmap gz <Plug>(del-word)w
nnoremap <Plug>(del-word) dw
noremap <Plug>(up) k
nnoremap gk <Plug>(up)x
onoremap W $
inoremap jk <Esc>
inoremap <C-b> <Left>
cnoremap <C-a> 3
nnoremap <leader>c :4
nnoremap dj jdd
nnoremap z1 <Nop>
nnoremap <leader>j <Cmd>normal! 2j<CR>x
nnoremap <leader>n <Cmd>normal J<CR>x
vnoremap <leader>u <Cmd>normal! o<CR>d
"""
CASES += [(NUMBERED, k, "txt", MAPRC) for k in [
    "xxU", "wHx", "vHd", "Jx", "3Jx", "JKx", "Lx", "vLd", "dLx", "dHx", " dx", "j dx", "j Dx", " sx", "2j xx", " ddx",
    " dix", "j x", "Qx", "13GQx", "gzx", "jgkx", "dWx", "yWP", "vWd", "iajkx", "iaj<Esc>x", "ijjkx", "iabc<C-b>X<Esc>",
    ":<C-a>d<CR>x", " c<CR>x", "djx", "15Gdjx", "fedjx", "qqjxq@qx", "qajxq@ax", "z1x", "dz1x", " jx", " nx", "jv u",
    "\"a ddp", "2 dx", "d dx", "f x", "r x", "g x", "ma'aJx", "Y", "jwYP", "v$Yp", ":nunmap Y<CR>wYP", ":unmap H<CR>jwHx",
    ":nmap H L<CR>Hx", ":nnoremap x dd<CR>jx.", ":nmapclear<CR>3Jx", ":nnoremap a b<CR>:nunmap a<CR>wax<Esc>",
    ":s/1/&&/<CR>j&", "qajddq3@a", "qaGjxq:1<CR>@aix<Esc>", ":normal Jx<CR>", ":normal! Jx<CR>", ":2,3normal  dp<CR>",
    ":normal Gjdd<CR>", ":%normal jdd<CR>", ":%normal dd<CR>", ":%normal yyp<CR>", ":2,4normal ox<CR>", ":%normal Lx<CR>", ":2,3normal dj<CR>",
    ":nmap j jj<CR>jx", ":nmap w wx<CR>w", ":nmap a b<CR>:nmap b a<CR>ax", ":nmap l lx<CR>3Gl", ":nmap u u.<CR>xxu",
    ":nmap dd ddk<CR>3Gdd", ":nmap <lt>C-a> <lt>C-a>j<CR>:1<CR>$<C-a>",
    ":normal vj<CR>d", ":normal ix<CR>x", ":normal d<CR>w", "qqxq", "qQjxq@qx", "qqxqqQxq", "v:normal! o<CR>", ":let mapleader = ','<CR>:nnoremap <lt>leader>d x<CR>,d dx",
    ":silent! nunmap nosuch<CR>x", ":silent! bogus<CR>x", ":nnoremap <lt>C-n> dd<CR><C-n>j<C-n>",
]]
# Mappings of the buffer (`<buffer>`, #129): before the global ones, the
# longest of both when the keys are there (`<nowait>` only stops a wait),
# `:nunmap` and `:mapclear` with or without `<buffer>`.
BUF, GLOBAL = ":nnoremap <lt>buffer> ", ":nnoremap "
CASES += [(NUMBERED, k) for k in [
    GLOBAL + "x dd<CR>" + BUF + "x J<CR>x", GLOBAL + "xj dd<CR>" + BUF + "x J<CR>xj", GLOBAL + "xj dd<CR>" + BUF + "x J<CR>xk",
    GLOBAL + "xj dd<CR>" + BUF + "<lt>nowait> x J<CR>xj", GLOBAL + "x dd<CR>" + BUF + "xj J<CR>xj", GLOBAL + "x dd<CR>" + BUF + "xj J<CR>xk",
    GLOBAL + "<lt>nowait> x dd<CR>" + BUF + "xj J<CR>xj", GLOBAL + "xj dd<CR>" + BUF + "xjk J<CR>xjl", GLOBAL + "xjk dd<CR>" + BUF + "xj J<CR>xjl",
    GLOBAL + "xjk dd<CR>" + BUF + "<lt>nowait> xj J<CR>xjk", GLOBAL + "x J<CR>" + BUF + "<lt>nowait> xj dd<CR>xl", BUF + "x J<CR>:split<CR>x",
    ":split<CR>" + BUF + "x J<CR><C-w>wx", BUF + "x J<CR>:normal x<CR>", BUF + "x J<CR>:normal! x<CR>", BUF + "x J<CR>qaxq@a", BUF + "x J<CR>x.",
    BUF + "w J<CR>dw", BUF + "x J<CR>:nunmap x<CR>x", GLOBAL + "x dd<CR>" + BUF + "x J<CR>:nunmap <lt>buffer> x<CR>x",
    GLOBAL + "x dd<CR>" + BUF + "x J<CR>:nunmap x<CR>x", BUF + "x J<CR>:nmapclear<CR>x", BUF + "x J<CR>:nmapclear <lt>buffer><CR>x",
    BUF + "x J<CR>:mapclear<CR>x", ":nmap <lt>buffer> x Y<CR>:nnoremap Y dd<CR>x", BUF + "x J<CR>:new<CR>:q<CR>x",
    ":nmap <lt>buffer> <lt>silent> 3 2j<CR>3x", BUF + "x J<CR>:nunmap <lt>buffer> x<CR>:nunmap <lt>buffer> x<CR>x",
]]
# A command that fails ends a macro; `x` on an empty line and `X` in the
# first column do nothing but do not fail.
CASES += [(PROSE, k) for k in ["qaxjq5@a", "qaXjq5@a", "jqaxjq5@a", "qalxjq5@a", "qahxjq5@a", "qa2xjq5@a", "qadljq5@a", "qaylpjq5@a",
                               "qawxq20@a", "qafoxq9@a", "qa/zzz<CR>xq@a", "qa:s/q/Q/<CR>xq2@ax", "qarZjq9@a", "qa~jq9@a", "qaJq9@a",
                               "qaddq9@a", "qa>>jq9@a", "qa<C-a>jq5@a", "qaguiwjq5@a", "qaYpjjq5@a", "qadiwjq5@a", "qatqxq5@a"]]
# <Tab> and <BS> in Insert mode under 'softtabstop', 'smarttab', 'expandtab'.
TABS = "abc\n\tx\n    y\n"
CASES += [(TABS, s + k) for s in ["", ":set sts=0<CR>", ":set noet<CR>", ":set noet sts=0<CR>", ":set nosta sts=0<CR>", ":set ts=4 sts=6 noet<CR>"]
          for k in ["A<Tab>x<Esc>", "A<Tab><Tab><BS>x<Esc>", "I<Tab><Tab><BS>x<Esc>", "A    <BS><BS>x<Esc>", "A  b<BS><BS>x<Esc>", "jA<Tab>x<Esc>",
                    "jI<BS>x<Esc>", "jjA<Tab><BS><BS>x<Esc>", "jjI<Tab>x<Esc>", "A<Tab> <BS><BS>x<Esc>", "A  <Esc>a<BS>x<Esc>", "jI <Tab>x<Esc>"]]
# Options of the buffer set by autocommands. The settings both editors get
# after the file is read would hide them, so the keys read it again (`:e!`).
# The extensions are ones Neovim has no file type plugin for.
AURC = """autocmd BufNewFile,BufRead *.foo setlocal ts=2 sts=2 sw=2 noet
autocmd BufRead *.bar set filetype=mytype
augroup mine
  autocmd!
  autocmd FileType mytype setlocal sw=3 sts=3
augroup END
"""
CASES += [("abc\n  def\n\tghi\n", ":e!<CR>" + k, ext, AURC) for ext in ["foo", "bar"] for k in [
    "I<Tab>x<Esc>>>", "jA<Tab><Tab>y<Esc>", "jjI<BS>z<Esc>", ":setlocal sw=6<CR>>>", ":set sw=5<CR>:new<CR>I<Tab>q<Esc>:q!<CR>>>",
    ":new<CR>:q<CR>A<Tab>y<Esc>", ":setglobal sw=7<CR>>>", ":set ft=mytype<CR>>>", ":setlocal ft=other et<CR>I<Tab>x<Esc>>>"]]
# `gc` / `gcc` (Neovim's built-in commenting; Vim has none, so its column
# of the report differs for all of these). The file type gives 'commentstring'.
COMM = "fn main() {\n    let a = 1;\n\n    // note\n    //   deep\n    let b = 2;\n\t\tnested();\n}\n// top\n//no space\n   \nlast\n"
GC = ["gcc", "jgcc", "3gcc", "jgcj", "jgc2j", "gcip", "jgcap", "gcG", "4Ggcgg", "jgc}", "jjjgck", "Vjgc", "jvjgc", "jl<C-v>jlgc", "jgcc.", "jgccj.", "jgccu",
      "jgccgcc", "3Ggcc", "11Ggcc", "4Ggcc", "4Ggcgc", "5Ggcgc", "9Ggcgc", "jgcgc", "4Gdgc", "9Gygcp", "5Gcgcx<Esc>", "jdgc", "jgcjgcc", "4Ggc2j",
      "9Ggcj", "10Ggcc", "7Ggcc", "jgcjugcc", "gcGgcG", "jgc3jjgcc", "jwgcc", "j$gcj", "Ggcc", "Ggck", "2gcj", "jqagccjq3@a", "jgcc:2<CR>.",
      ":set cms=#%s<CR>jgcjgcc", ":setlocal commentstring=/*\\ %s\\ */<CR>jgcjjgcc", ":set cms=<CR>jgcj", ":nunmap gcc<CR>jgccx",
      ":nmap <lt>Space>/ gc<CR>j /j", ":vmap <lt>Space>/ gc<CR>jVj /", ":nunmap gc<CR>jgcc", ":ounmap gc<CR>4Ggcgc", "jv:normal gcc<CR>", ":2,3normal gcc<CR>",
      ":g/let/normal gcc<CR>", "jgcc:s/a/b/<CR>u", "jwgcip", "jjj$gck", "5G$gck", "Gwgcgg", "jwvjgc", "jwVjgc", "jwvkgc", "4G$gcgc", "5Gwdgc", "jwgc}", "jeegcw",
      "jwgcG", "3G$gcc", "jw3gcc", "jwgcc.", "j$gcj."]
CASES += [(COMM, k, "rs") for k in GC]
CASES += [(COMM.replace("//", "#"), k, "py") for k in GC[:24]]
CASES += [(COMM.replace("// top", "<!-- top -->").replace("//no space", "<!--no space-->  "), k, "md") for k in ["gcc", "jgcj", "9Ggcc", "10Ggcc", "9Ggcgc", "jgccgcc", "Vjgc", "gcGgcG"]]
CASES += [(COMM, k, "txt") for k in ["gcc", "jgcj", "11Ggcc", "4Ggcgc", "gcG"]]
# Terraform and HCL: `#` comments, and the ftplugin's indent options (`:e!`
# reads them again). Neovim calls a `.tf` file terraform only when a line
# starts with something else than `;` or `/`.
CASES += [(COMM.replace("//", "#"), k, ext) for ext in ["tf", "hcl"] for k in ["gcc", "jgcj", "9Ggcc", "gcG", ":e!<CR>jI<Tab>x<Esc>>>", ":e!<CR>Gi<Tab><Tab><BS>x<Esc>"]]
CASES += [(COMM, k, "tfvars") for k in ["gcc", "jgcj"]]
# SQL: `--` comments, also for gq.
SQLC = "-- one two three four five six seven eight nine ten eleven twelve\n-- thirteen\nselect 1; -- a comment at the end that is long enough to wrap around\n\n// other\n// lines\n"
CASES += [(SQLC, k, "sql") for k in ["gcc", "jgcj", ":set nonu<CR>gqip", ":set tw=30<CR>gqip", ":set tw=30<CR>jjgqq", ":set tw=20<CR>Ggqk", "Gkgcc"]]
# Folds by indent (#61): a closed fold is one line for moving and is taken
# whole by operators; 'foldopen' opens it for some motions, Insert mode too.
FOLDS = "a\n    b\n    c\nd\n    e\n        f\n        g\n    h\ni\n    j\n\n    k\nl\n"
CASES += [(FOLDS, k, "txt", "set foldmethod=indent\n") for k in [
    "jx", "jdd", "j2dd", "jyyp", "jyyP", "j>>", "jccx<Esc>", "jdj", "jdk", "jjjdd", "jjjjx", "4Gjjx", "Gkkx", "6Gx", "6Gdd", "6Gjx", "6Gkx", "3Gkx",
    "jzojx", "jzojjx", "4Gzojjx", "4GzOjjx", "zRjjjx", "zRzMjjx", "zrjjjjjx", "zr2zmjjx", "zjx", "2zjx", "Gzkx", "G2zkx", "5Gzo7G[zx", "5Gzo6G]zx",
    "jix<Esc>", "jox<Esc>", "jOx<Esc>", "jAx<Esc>", "jlx", "j$x", "jwx", "/f<CR>x", "6Gzvx", "jzajjx", "jzajzax", "5GzAjx", "5GzOzcjx", "5GzOzCjx",
    "zijjx", "zizijx", "jVd", "3GVd", "jVjd", "jvjd", ":set fdl=1<CR>jjjjx", ":4<CR>jx", "Gzkzkx", "dzj", "jdw", "jD", "jywP", "jddu", "jddujx",
    "Mx", "Lx", "Hjx", "jgjx", "Ggkgkx", ":set fml=3<CR>jjjjx", ":set fdn=1<CR>4Gjjx", "jzcx", "4Gzc", "2zojx", "jzo2zcjx", "jjjzojzcx",
    # zn zN zx zX, and zo zc za in Visual mode (stage 3).
    "znjx", "znzNjx", "zRzxjjx", "zR6GzXx", "zR6Gzxx", "jzozXjx", "zNjx", "VGzojx", "VGzOjx", "zRVGzcjx", "zRVGzCjx", "zR3GVjzcx",
    "jVjjzojx", "4GVjjzojx", "Vzox", "jvjzojx", "zRjVjzajx", "zRjvjzajx", "4G<C-v>jzojx", "zRGVggzcjx", "zRjVzxjx", "3G$x", "3G$hx", "zR3G$x",
]]
# Folds by markers (stage 3): with and without levels, a `{{{1` after a
# fold of level 2 ends both; edits that add or remove markers.
MARKERS = "a {{{\nb\nc {{{\nd\ne }}}\nf\ng }}}\nh\ni {{{1\nj\nk {{{2\nl\nm\nn {{{1\no\np }}}1\nq\n"
CASES += [(MARKERS, k, "txt", "set foldmethod=marker\n") for k in [
    "jx", "jdd", "zojx", "zojjx", "zojjjx", "zRjjjx", "8Gjx", "8Gjjx", "8Gjjjx", "9Gzojjx", "9Gzojjjx", "zjx", "2zjx", "3zjx", "Gzkx", "G2zkx",
    "zRzMjx", "zrjjjx", "zr8Gjjx", "zr10Gjjx", "zRzx3Gzcjx", "zR5Gzcjx", "9GzOjjjjx", "9GzojzCx", "]zx", "zo]zx", "zo3G[zx",
    "A}}}<Esc>jx", "8GA {{{<Esc>jx", "zojA}}}<Esc>jx", "5G$xxxggjx", "zR3G$xxxggjjjx", "9G$x9Gjx", "zR14G$xggGkx", "zRzM:2<CR>A {{{<Esc>jx",
    ":set fmr=[[,]]<CR>jx", ":set fdm=indent<CR>jx", ":set fdm=indent<CR>:set fdm=marker<CR>jx", ":set fdl=1<CR>jjjx", ":set fdl=1<CR>10Gjjx",
]]
# `zf` / `zd` / `zE` add and remove markers, in 'commentstring' unless the
# line ends in a comment.
CASES += [(MARKERS, k, "txt", "set foldmethod=marker\n") for k in [
    "8Gzfj", "8GzfjGx", "8GzfjjzfjGx", "zR3Gzd", "zR3GzdGx", "9GzD", "zR9GzD", "zR11GzD", "zE", "zR10GzdGx", "8GVjzf", "zRVGzd", "zRVGzD", "Gzfk", "zd", "8Gzd",
]]
CASES += [("a\nb\n// c\nd\ne\nf -> g\n", k, ext, "set foldmethod=marker\n") for ext in ["c", "txt", "foo"] for k in ["zfj", "jjzfj", "zfjzd", "zfGzE", "zfjjjzfjzRzE", "5Gzfj"]]
CASES += [("a [[\nb\nc [[2\nd\ne ]]\nf ]]1\ng\n", k, "txt", "set foldmethod=marker foldmarker=[[,]]\n") for k in ["jx", "zojx", "zojjx", "zRzMjjx", "Gkx"]]
# Manual folds (stage 2): made with `zf`, `zF`, `:fold`, nested, deleted,
# and moved with the edits as Vim's `foldMarkAdjust` (also by undo, and in
# the other window); a closed fold puts the desired column in column 0.
CASES += [(NUMBERED, k) for k in [
    "jzfjjx", "jzfjx", "jzfjzojx", "jjjzfkjx", "jzf2jzojjx", "3zFjx", "3zFzojjjx", "jVjzfjx", "jvjzfjx", "jzfzfjx", "jzffjx", "jzfapjx",
    "jlllzfjzojx", "3Glllzfkzojx", "jzfjggOnew<Esc>jjx", "jzfjjjddggjx", "jjjzfjggddjx", "jzfjddujx", "jzfjzojddkzcjx", "jzfjzojA<CR>y<Esc>zcjx",
    "jzfjzojox<Esc>zcjx", "jzfjzoOx<Esc>zcjx", "jzfjzokJzcjx", "jzfjzfjzojx", "jzfjzfjzOjx", "jzfjzfjzojjx", "jzfjzdjx", "jzfjzfjzdjx",
    "jzfjzfjzDjx", "jzfjjzfjzEx", "zdx", "zDx", "zEx", "jzfjzojVjzdjx", "jzfjjjzfjggVGzdx", ":2,4fold<CR>jx", ":2,4fo<CR>:3foldopen<CR>jx",
    ":2,3fold<CR>:4,5fold<CR>:%foldopen<CR>jjx", ":2,3fold<CR>:4,5fold<CR>:%foldopen<CR>:%foldc<CR>jx", ":2,3fold<CR>:2,5fold<CR>:2foldopen!<CR>jx",
    ":2,3fold<CR>:2,5fold<CR>:2foldopen<CR>jx", ":2,3fold<CR>:2,5fold<CR>:%foldo!<CR>:2foldclose<CR>jx", ":2,3fold<CR>:2,5fold<CR>:%foldo!<CR>:2foldc!<CR>jx",
    ":foldopen<CR>x", "jzfj:sp<CR>jx", "jzfj:sp<CR>ggOx<Esc><C-w>wjx", "jzfjzoggOx<Esc><C-w>w:q<CR>jjx", "xjzfjj.x", "jzfjzojddzcjx", "jzf2jzojdduzcjx",
    "jzf3jzojjddkzcjx", "jzfj:set fdl=1<CR>jx", "jzfjzfjzo:set fdl=1<CR>jx", "jjzfjzokkzf3jzojx", "jzfjjjzfjzo2Gzojx", "jzfjzijx", "jzfjzizijx",
    "jzfjjyyPggjx", "jzfjGpggjx", "jzfjzoGp2Gzcjx", ":3,4fold<CR>:2,5fold<CR>:%foldo!<CR>2Gdd3Gzcjx", ":3,4fold<CR>:2,5fold<CR>:%foldo!<CR>4G2ddggjx",
    ":3,4fold<CR>:%foldo<CR>:g/4/d<CR>ggjx", "jzfjzo:2s/line/a\\rb/<CR>2Gzcjx", "jzfjzoyyp2Gzcjx", "jzfjzojyypu2Gzcjx", "jzf4jzojjddu2Gzcjx",
]]
CASES += [(FOLDS, k, "txt", "set foldmethod=indent\n") for k in ["zfjx", "jzdx", "jzDx", "zEx", ":fold<CR>jx", "jVjzfx", "3zFx", "jzfzfx"]]

# Tab pages. The keys end in a window on the file that is compared; an
# edit made in one tab page moves the cursors of the others.
CASES += [(NUMBERED, k) for k in [
    ":tabnew<CR>gTx", ":tabnew<CR>gtjx", ":tabnew<CR>:q<CR>jx", ":tabnew<CR>:tabclose<CR>x", ":tabnew<CR>:tabnew<CR>1gtjx", ":tabnew<CR>:tabnew<CR>:tabfirst<CR>x",
    ":tabnew<CR>:-tabnew<CR>:tablast<CR>:tabp 2<CR>x", ":tabnew<CR>:0tabnew<CR>3gtgTgTx", ":tabnew<CR>:tabnew<CR>2gT2gTgTjx", ":tabnew<CR>99gtgtx",
    "3G:tab split<CR>ggddgTx", "3G:tab split<CR>Gdd1gtx", "5G:tab split<CR>ggOnew<Esc>gtx", "3G:tab split<CR>:q<CR>x", "3G:tab split<CR>jdd:tabclose<CR>x",
    ":tab split<CR>:tabmove 0<CR>jddgtx", ":tabnew<CR>:tabmove 0<CR>gtjx", ":tabnew<CR>:tabm -1<CR>:tabnext 2<CR>x", "3G<C-w>sgg<C-w>Tddgtx", "3G<C-w>s<C-w>Tgtx",
    "<C-w>T", ":sp<CR>:tab split<CR>:tabclose<CR>jx", ":tabnew<CR>:tabnew<CR>:tabonly<CR>:tabclose<CR>", ":tab split<CR>:tab split<CR>:tabclose 1<CR>jx",
    "3G:tabnew<CR>:tabnext<CR>:tabclose $<CR>x", ":tabnew<CR>:$tabnext<CR>:tabN<CR>jx", ":tabedit<CR>:tabr<CR>:tabl<CR>:tabfir<CR>x", "qagTxq:tabnew<CR>@a", ":tabnew<CR>:close<CR>jx", "3G:tab split<CR><C-w>cx", ":tabnew<CR><C-w>qjx", ":close<CR>x",
]]
# Diff mode (#15): the file against a buffer typed in a window on its left
# (one line changed, one only in the file, one only in the other). The keys
# end in the file's window. The text is short: Neovim folds long unchanged
# runs, and kiri has no folds.
DIFFT = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n"
DIFFSETUP = ":diffthis<CR>:vnew<CR>ione<CR>TWO<CR>three<CR>five<CR>six<CR>new<CR>seven<CR>eight<Esc>:diffthis<CR><C-w>l"
CASES += [(DIFFT, DIFFSETUP + k) for k in [
    "gg]c", "gg]c]c", "gg]c]c]c", "gg]c]c]c]c", "gg3]c", "gg9]c", "G[c", "G2[c", "G9[c", "4G[c", "ggd]c", "Gd[c", "gg]cdo", "4Gdo", "7Gdo",
    "8Gdo", "ggdo", "gg]cdou", ":%diffget<CR>", ":2,4diffget<CR>", ":%diffget<CR>u", "<C-w>hgg]cdp<C-w>l", "<C-w>h4Gdp<C-w>l",
    "<C-w>hGdp<C-w>l", "<C-w>h6Gdp<C-w>l", "<C-w>h6Gdpj<C-w>l", "<C-w>h6Gdpjk<C-w>l", "<C-w>h4G<C-w>lx", ":diffoff<CR>gg]cx", ":diffoff!<CR>4Gdox", "gg]c]cx", "5Gjdo",
]]
# Differences from Neovim that are accepted, with the reason.
KNOWN = {
    (NUMBERED, "3GmA:e b.txt<CR>d'A:e #<CR>x"): "An operator to a file mark in another file: Vim fails (E20), and so does kiri; "
                                               "Neovim goes into that file and applies the operator from the same line there",
    (NUMBERED, "jzf2jzojdduzcjx"): "Undoing `dd` of the middle line of a 3-line manual fold: Neovim leaves a 1-line fold, kiri "
                                   "makes it 3 lines again as Vim's `foldMarkAdjust` does for undo (Neovim does too for a 5-line fold)",
    (COMM, "jwgc}"): "Neovim's `gc` does nothing when an exclusive motion ends in column 0 and the cursor is in the indent but not in "
                     "column 0 (its `g@` function sees the start mark after the end mark); kiri comments the lines",
    (NUMBERED, ":nnoremap xj dd<CR>:nnoremap <lt>buffer> <lt>nowait> x J<CR>xj"):
        "`<nowait>` with the longer keys typed already: Neovim has them all in its typeahead and takes the longer mapping "
        "(`:h map-nowait`); kiri gets keys one at a time, as typed, and the `<nowait>` one runs before the next comes",
    (NUMBERED, ":nnoremap xjk dd<CR>:nnoremap <lt>buffer> <lt>nowait> xj J<CR>xjk"): "The same, `<nowait>` with the longer keys typed already",
}
# (A case is known by its text and keys; one with a kirirc by all four.)
assert set(KNOWN) <= {c if len(c) > 3 else c[:2] for c in CASES}, "KNOWN lists a case that is not in CASES"
SETTINGS = "set ai et sw=4 sts=4 ts=8 ic scs nosi ws nojs bs=indent,eol,start"
REGS = '"0123456789-abcdefghijklmnopqrstuvwxyz'
# One key per item: `<CR>`-style names stay whole, everything else is a char.
KEY = re.compile(r"<(?:Esc|CR|BS|Tab|lt|C-[a-z\"^])>|.", re.S)

def vim_keys(k):
    s = k.replace("\\", "\\\\").replace('"', '\\"')
    return re.sub(r"<(Esc|CR|BS|Tab|lt|C-[a-z\"^])>", lambda m: "\\<" + m.group(1) + ">", s)

def run(args, path, text):
    with open(path, "w", newline="") as f:
        f.write(text)
    try:
        # In the case's directory: a case that edits another file (`:e b.txt`)
        # must not leave it in the repository.
        subprocess.run(args + [path], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20,
                       cwd=os.path.dirname(path))
    except subprocess.TimeoutExpired:
        return "<timeout>"
    with open(path, newline="") as f:
        return f.read()

def run_nvim(text, keys, opts, path, rc=None):
    with open(path, "w", newline="") as f:
        f.write(text)
    nv = Nvim([opts.nvim, "--embed", "--headless", "--clean", *(["-u", rc] if rc else []), "-n", path], cwd=os.path.dirname(path))
    try:
        nv.request("nvim_command", SETTINGS)
        # One call: Nvim answers requests only when idle, not while waiting
        # for the rest of a command, so a request per key could deadlock.
        # The trailing <Esc>s leave any pending state before `nvim_eval`.
        typed = "".join("<lt>" if k == "<" else k for k in KEY.findall(keys))
        nv.request("nvim_input", typed + "<Esc><Esc>")
        line, col = nv.request("nvim_eval", "[line('.'), charcol('.')]")
        regs = {}
        for r in REGS:
            t = nv.request("nvim_call_function", "getreg", [r])
            if t:
                kind = nv.request("nvim_call_function", "getregtype", [r])
                # A recorded macro can hold a K_IGNORE (bytes 80 fd 35) that
                # Nvim puts after a character argument: not a key.
                t = t.replace("\ufffd\ufffd5", "")
                regs[r] = (t, "line" if kind == "V" else "block" if kind.startswith("\x16") else "char")
        try:
            nv.request("nvim_command", "w")
        except RuntimeError:
            pass  # e.g. E32 in an unnamed buffer: kiri fails the same way
    except (EOFError, RuntimeError, OSError, TimeoutError) as e:
        return f"<error: {e}>", None
    finally:
        nv.close()
    with open(path, newline="") as f:
        return f.read(), {"cursor": (line - 1, col - 1), "regs": regs}

def run_kiri(text, keys, opts, path, rc=None):
    with open(path, "w", newline="") as f:
        f.write(text)
    # `remap`: the keys go through the mappings of the kirirc, as typed keys
    # do in Neovim (without it an RPC caller gets the built-in ones only).
    calls = [("keys", {"keys": keys + "<Esc><Esc>", "remap": True}), ("state", {}), ("registers", {}), ("ex", {"cmd": "w"})]
    inp = "".join(json.dumps({"id": i, "method": m, "params": p}) + "\n" for i, (m, p) in enumerate(calls))
    try:
        out = subprocess.run([opts.kiri, "--embed", "--clean", *(["-u", rc] if rc else []), "-c", "set nosi sts=4", path], input=inp,
                             capture_output=True, text=True, timeout=20, cwd=os.path.dirname(path)).stdout
    except subprocess.TimeoutExpired:
        return "<timeout>", None
    res = {}
    for line in out.splitlines():
        m = json.loads(line)
        res[m.get("id")] = m.get("result")
    st, regs = res.get(1), res.get(2)
    if st is None or regs is None:
        return f"<error: {out[-200:]!r}>", None
    with open(path, newline="") as f:
        text = f.read()
    return text, {"cursor": (st["cursor"]["line"], st["cursor"]["col"]),
                  "regs": {r: (v["text"], "line" if v["linewise"] else "block" if v.get("blockwise") else "char") for r, v in regs.items()}}

def run_vim(text, keys, opts, path, rc=None):
    norm = 'exe "norm ' + vim_keys(keys) + '"'
    # `wq` only closes a window when there are several; `qa!` then exits.
    args = [opts.vim, "-u", rc or "NONE", "-i", "NONE", "-N", "-n", "-es", "-c", SETTINGS,
            "-c", "1", "-c", norm, "-c", "wq", "-c", "qa!"]
    return run(args, path, text)

def run_case(i, text, keys, opts, work, ext="txt", rc=None):
    # The extension sets the file type, which can matter (e.g. 'comments').
    # `rc` is the text of a kirirc that all three read (`-u`): mappings.
    if rc:
        with open(os.path.join(work, f"{i}.rc"), "w") as f:
            f.write(rc)
        rc = f.name
    n = run_nvim(text, keys, opts, os.path.join(work, f"{i}-n.{ext}"), rc)
    k = run_kiri(text, keys, opts, os.path.join(work, f"{i}-k.{ext}"), rc)
    v = None if opts.no_vim else run_vim(text, keys, opts, os.path.join(work, f"{i}-v.{ext}"), rc)
    return n, k, v

def version(exe):
    out = subprocess.run([exe, "--version"], capture_output=True, text=True).stdout.splitlines()
    patches = next((l for l in out if l.startswith("Included patches")), "")
    return " ".join(x for x in [out[0] if out else "?", patches] if x)

def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("kiri")
    ap.add_argument("--vim", default="vim")
    ap.add_argument("--nvim", default="nvim")
    ap.add_argument("-j", "--jobs", type=int, default=os.cpu_count() or 4)
    ap.add_argument("-k", "--keys", metavar="TEXT", help="run only the cases whose keys contain TEXT (while working on one command)")
    ap.add_argument("--no-vim", action="store_true", help="skip the Vim run (a reference only; it does not decide the result)")
    ap.add_argument("--cases", metavar="FILE", help="run only the cases numbered in FILE (their places in CASES, from 0,"
                    " separated by white space)")
    ap.add_argument("--results", metavar="FILE", help="also write which cases match Neovim and which do not, as JSON"
                    " ({\"match\": [...], \"differ\": [...]}, by their places in CASES; a known difference differs)")
    opts = ap.parse_args()
    only = {int(x) for x in open(opts.cases).read().split()} if opts.cases else None
    places = [i for i, c in enumerate(CASES) if (opts.keys is None or opts.keys in c[1]) and (only is None or i in only)]
    cases = [CASES[i] for i in places]
    opts.kiri = os.path.abspath(shutil.which(opts.kiri) or opts.kiri)
    for exe in (opts.nvim,) if opts.no_vim else (opts.vim, opts.nvim):
        if not shutil.which(exe):
            sys.exit(f"{exe}: not found")
    print("" if opts.no_vim else f"vim : {version(opts.vim)}\n", f"nvim: {version(opts.nvim)}\n", sep="")
    work = tempfile.mkdtemp(prefix="kiri-compat-")
    with concurrent.futures.ThreadPoolExecutor(opts.jobs) as ex:
        results = list(ex.map(lambda c: run_case(c[0], c[1][0], c[1][1], opts, work, *c[1][2:]), enumerate(cases)))
    shutil.rmtree(work, ignore_errors=True)

    unexpected, fixed, known, vim_diff, match, differ = [], [], [], [], [], []
    for at, (text, keys, *more), ((nf, ns), (kf, ks), vf) in zip(places, cases, results):
        case = (text, keys, *more) if len(more) > 1 else (text, keys)
        what = [w for w, a, b in (("file", nf, kf), ("cursor", ns and ns["cursor"], ks and ks["cursor"]),
                                  ("registers", ns and ns["regs"], ks and ks["regs"])) if a != b]
        (differ if what else match).append(at)
        if vf is not None and vf != nf:
            vim_diff.append((keys, text, vf, nf))
        if what and case not in KNOWN:
            unexpected.append((keys + (f" rc={more[1]!r}" if len(more) > 1 else ""), text, what, (nf, ns), (kf, ks)))
        elif not what and case in KNOWN:
            fixed.append(keys)
        elif what:
            known.append(case)
    for keys, text, what, (nf, ns), (kf, ks) in unexpected:
        print(f"DIFF ({', '.join(what)}) keys={keys!r} text={text[:24]!r}")
        if "file" in what:
            print(f"   nvim: {nf!r}\n   kiri: {kf!r}")
        for part in ("cursor", "regs"):
            if ns and ks and ns[part] != ks[part]:
                print(f"   nvim {part}: {ns[part]!r}\n   kiri {part}: {ks[part]!r}")
    for keys, text, vf, nf in vim_diff:
        print(f"VIM!=NVIM keys={keys!r} text={text[:24]!r}\n   vim : {vf!r}\n   nvim: {nf!r}")
    for case in known:
        print(f"known: keys={case[1]!r} ({KNOWN[case]})")
    for keys in fixed:
        print(f"FIXED: keys={keys!r} now matches Neovim; remove it from KNOWN")
    if opts.results:
        with open(opts.results, "w") as f:
            json.dump({"match": match, "differ": differ}, f)
    n = len(cases)
    print(f"\nkiri == Neovim (file, cursor, registers): {n - len(unexpected) - len(known)}/{n}  "
          f"({len(known)} known, {len(unexpected)} unexpected)")
    if not opts.no_vim:
        print(f"Vim (:normal, file only) != Neovim: {len(vim_diff)}/{n}")
    sys.exit(1 if unexpected or fixed else 0)

if __name__ == "__main__":
    main()
