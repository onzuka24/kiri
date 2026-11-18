"""Differential test: run the same keys on the same text in Vim, Neovim and kiri,
then compare the written files byte for byte.

usage: python3 tools/vim_compat.py target/release/kiri

Vim/Neovim run the keys through `:exe "norm ..."`; kiri gets them as real key
input. Known artefacts of `:normal` (not kiri bugs): all changes inside one
`:normal` form a single undo block, and a failing motion aborts the rest.
"""
import subprocess, sys, os, re, tempfile
KIRI = sys.argv[1]
W = tempfile.mkdtemp(prefix="kiri-compat-")
CODE = "fn main() {\n    let x = foo(a, b);\n    if x > 1 {\n        bar(\"hi there\", 'c');\n    }\n}\n"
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
]
def vim_keys(k):
    s = k.replace("\\", "\\\\").replace('"', '\\"')
    return re.sub(r"<(Esc|CR|BS|Tab|C-[a-z\"])>", lambda m: "\\<" + m.group(1) + ">", s)
def run_vim(text, keys, exe):
    p = os.path.join(W, "v.txt"); open(p, "w", newline="").write(text)
    args = [exe, "-u", "NONE", "-i", "NONE", "-N", "-n", "-es", "-c", "set ai et sw=4 sts=4 ts=8 ic scs nosi ws nojs bs=indent,eol,start", "-c", "1",
            "-c", 'exe "norm ' + vim_keys(keys) + '"', "-c", "wq", "-c", "qa!", p]
    if exe == "nvim": args = ["nvim", "--clean", "--headless", "-n", "-c", "set ai et sw=4 sts=4 ts=8 ic scs nosi ws nojs bs=indent,eol,start", "-c", "1", "-c", 'exe "norm ' + vim_keys(keys) + '"', "-c", "wq", "-c", "qa!", p]
    subprocess.run(args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
    return open(p, newline="").read()
def run_kiri(text, keys):
    p = os.path.join(W, "k.txt"); open(p, "w", newline="").write(text)
    subprocess.run([KIRI, "--headless", "--clean", "-c", "set nosi", "--keys", keys + "<Esc><Esc>:wq!<CR>", p], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
    return open(p, newline="").read()
fails = 0
nfails = 0; vn = 0
for text, keys in CASES:
    v = run_vim(text, keys, "vim"); n = run_vim(text, keys, "nvim"); k = run_kiri(text, keys)
    vn += v != n
    if v != k or n != k:
        fails += v != k; nfails += n != k
        print(f"DIFF keys={keys!r} text={text[:24]!r}\n   vim : {v!r}\n   nvim: {n!r}\n   kiri: {k!r}")
print(f"\nkiri == Vim   : {len(CASES) - fails}/{len(CASES)}")
print(f"kiri == Neovim: {len(CASES) - nfails}/{len(CASES)}")
print(f"(Vim != Neovim on {vn} cases)")
