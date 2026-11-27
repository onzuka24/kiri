//! Line diffs: which lines changed between two texts (Myers' algorithm),
//! and the unified format of `diff -u` / `git diff`. Used when the deep fog
//! clears (#75); the gaslight view (#39) can use the same.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// A run of lines that differ: `a[a0..a1]` became `b[b0..b1]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub a0: usize,
    pub a1: usize,
    pub b0: usize,
    pub b1: usize,
}

/// Past this many differing lines the middle is taken as one change: the
/// search would cost too much, and a person reads such a diff as "all new".
const MAX_D: usize = 1000;

/// The changes that turn `a` into `b`, in order.
pub fn diff<S: AsRef<str>>(a: &[S], b: &[S]) -> Vec<Change> {
    diff_limited(a, b, MAX_D)
}

/// As `diff`, giving up after `max_d` differing lines: the lines between
/// the alike ends are then one change. The search costs about `max_d`
/// times the lines between those ends, and `max_d²` memory.
pub fn diff_limited<S: AsRef<str>>(a: &[S], b: &[S], max_d: usize) -> Vec<Change> {
    // Lines alike at both ends are not part of the search.
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre].as_ref() == b[pre].as_ref() {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf].as_ref() == b[b.len() - 1 - suf].as_ref() {
        suf += 1;
    }
    let hash = |s: &str| {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        h.finish()
    };
    let (ha, hb): (Vec<u64>, Vec<u64>) = (a[pre..a.len() - suf].iter().map(|s| hash(s.as_ref())).collect(), b[pre..b.len() - suf].iter().map(|s| hash(s.as_ref())).collect());
    let mut out = Vec::new();
    for c in myers(&ha, &hb, max_d) {
        out.push(Change { a0: c.a0 + pre, a1: c.a1 + pre, b0: c.b0 + pre, b1: c.b1 + pre });
    }
    out
}

/// Myers' O(ND) search over hashed lines.
fn myers(a: &[u64], b: &[u64], max_d: usize) -> Vec<Change> {
    let (n, m) = (a.len(), b.len());
    if n == 0 && m == 0 {
        return Vec::new();
    }
    if n == 0 || m == 0 {
        return vec![Change { a0: 0, a1: n, b0: 0, b1: m }];
    }
    let max = (n + m).min(max_d);
    let off = max as isize + 1;
    let mut v = vec![0isize; 2 * max + 3];
    // The diagonals `-d..=d` of `v` before step `d` (only those are read
    // on the way back).
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'search: for d in 0..=max as isize {
        trace.push(v[(off - d) as usize..=(off + d) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let i = (k + off) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) { v[i + 1] } else { v[i - 1] + 1 };
            let mut y = x - k;
            while (x as usize) < n && (y as usize) < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x as usize >= n && y as usize >= m {
                found = Some(d);
                break 'search;
            }
            k += 2;
        }
    }
    let Some(dmax) = found else {
        return vec![Change { a0: 0, a1: n, b0: 0, b1: m }];
    };
    // Walk back through the trace: one step (an inserted or a deleted
    // line) per d, with the matching lines (the snake) before it.
    let (mut x, mut y) = (n as isize, m as isize);
    let mut steps: Vec<(bool, usize, usize)> = Vec::new(); // (is a delete, a index, b index)
    for d in (1..=dmax).rev() {
        let t = &trace[d as usize];
        let at = |k: isize| t[(k + d) as usize];
        let k = x - y;
        let down = k == -d || (k != d && at(k - 1) < at(k + 1));
        let pk = if down { k + 1 } else { k - 1 };
        let px = at(pk);
        let py = px - pk;
        // The snake from (px, py) after the step goes to (x, y).
        let (sx, sy) = if down { (px, py + 1) } else { (px + 1, py) };
        while x > sx && y > sy {
            x -= 1;
            y -= 1;
        }
        if down {
            steps.push((false, px as usize, py as usize));
        } else {
            steps.push((true, px as usize, py as usize));
        }
        x = px;
        y = py;
    }
    steps.reverse();
    // Runs of steps with no matching lines between them are one change.
    let mut out: Vec<Change> = Vec::new();
    for (del, ai, bi) in steps {
        let c = if del { Change { a0: ai, a1: ai + 1, b0: bi, b1: bi } } else { Change { a0: ai, a1: ai, b0: bi, b1: bi + 1 } };
        match out.last_mut() {
            Some(l) if l.a1 == c.a0 && l.b1 == c.b0 => {
                l.a1 = c.a1;
                l.b1 = c.b1;
            }
            _ => out.push(c),
        }
    }
    out
}

/// Lines added and removed.
pub fn stats(changes: &[Change]) -> (usize, usize) {
    changes.iter().fold((0, 0), |(add, rem), c| (add + c.b1 - c.b0, rem + c.a1 - c.a0))
}

/// The changes in the unified format, with `context` lines around them.
/// `a_name` / `b_name` go on the `---` / `+++` lines. Empty if nothing
/// changed.
pub fn unified<S: AsRef<str>>(a_name: &str, b_name: &str, a: &[S], b: &[S], context: usize) -> String {
    let changes = diff(a, b);
    if changes.is_empty() {
        return String::new();
    }
    let mut out = format!("--- {a_name}\n+++ {b_name}\n");
    let mut i = 0;
    while i < changes.len() {
        // Changes whose contexts meet go into one hunk.
        let mut j = i;
        while j + 1 < changes.len() && changes[j + 1].a0 - changes[j].a1 <= 2 * context {
            j += 1;
        }
        let a0 = changes[i].a0.saturating_sub(context);
        let a1 = (changes[j].a1 + context).min(a.len());
        let b0 = changes[i].b0.saturating_sub(context);
        let b1 = (changes[j].b1 + context).min(b.len());
        let range = |start: usize, len: usize| if len == 0 { format!("{start},0") } else if len == 1 { format!("{}", start + 1) } else { format!("{},{len}", start + 1) };
        out.push_str(&format!("@@ -{} +{} @@\n", range(a0, a1 - a0), range(b0, b1 - b0)));
        let mut ai = a0;
        for c in &changes[i..=j] {
            for l in &a[ai..c.a0] {
                out.push_str(&format!(" {}\n", l.as_ref()));
            }
            for l in &a[c.a0..c.a1] {
                out.push_str(&format!("-{}\n", l.as_ref()));
            }
            for l in &b[c.b0..c.b1] {
                out.push_str(&format!("+{}\n", l.as_ref()));
            }
            ai = c.a1;
        }
        for l in &a[ai..a1] {
            out.push_str(&format!(" {}\n", l.as_ref()));
        }
        i = j + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<&str> {
        if s.is_empty() {
            Vec::new()
        } else {
            s.split('\n').collect()
        }
    }

    /// Applying the changes to `a` gives `b`.
    fn apply(a: &[&str], b: &[&str], changes: &[Change]) -> Vec<String> {
        let mut out = Vec::new();
        let mut ai = 0;
        for c in changes {
            out.extend(a[ai..c.a0].iter().map(|s| s.to_string()));
            out.extend(b[c.b0..c.b1].iter().map(|s| s.to_string()));
            ai = c.a1;
        }
        out.extend(a[ai..].iter().map(|s| s.to_string()));
        out
    }

    #[test]
    fn changes() {
        let (a, b) = (lines("a\nb\nc\nd\ne"), lines("a\nB\nc\nd\nx\ne\nf"));
        let c = diff(&a, &b);
        assert_eq!(c, vec![Change { a0: 1, a1: 2, b0: 1, b1: 2 }, Change { a0: 4, a1: 4, b0: 4, b1: 5 }, Change { a0: 5, a1: 5, b0: 6, b1: 7 }]);
        assert_eq!(stats(&c), (3, 1));
        assert_eq!(diff(&a, &a), vec![]);
        assert_eq!(diff(&lines(""), &lines("x\ny")), vec![Change { a0: 0, a1: 0, b0: 0, b1: 2 }]);
        assert_eq!(diff(&lines("x\ny"), &lines("")), vec![Change { a0: 0, a1: 2, b0: 0, b1: 0 }]);
        // Whatever the texts, the changes turn one into the other, and are
        // as few lines as can be (a line moved is one out and one in).
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..300 {
            let mk = |r: &mut dyn FnMut(u64) -> u64| (0..r(12)).map(|_| ["a", "b", "c", ""][r(4) as usize]).collect::<Vec<_>>();
            let (a, b) = (mk(&mut rnd), mk(&mut rnd));
            let c = diff(&a, &b);
            assert_eq!(apply(&a, &b, &c), b.iter().map(|s| s.to_string()).collect::<Vec<_>>(), "{a:?} -> {b:?}");
            assert!(c.windows(2).all(|w| w[0].a1 < w[1].a0 || w[0].b1 < w[1].b0), "{c:?}");
        }
    }

    #[test]
    fn unified_format() {
        let a: Vec<String> = (1..=12).map(|i| format!("line {i}")).collect();
        let mut b = a.clone();
        b[1] = "LINE 2".into();
        b.insert(11, "new".into());
        let u = unified("a/f.txt", "b/f.txt", &a, &b, 3);
        assert_eq!(
            u,
            "--- a/f.txt\n+++ b/f.txt\n@@ -1,5 +1,5 @@\n line 1\n-line 2\n+LINE 2\n line 3\n line 4\n line 5\n@@ -9,4 +9,5 @@\n line 9\n line 10\n line 11\n+new\n line 12\n"
        );
        // Close changes share a hunk; nothing changed gives nothing.
        let mut c = a.clone();
        c[3] = "x".into();
        c[8] = "y".into();
        assert_eq!(unified("a", "b", &a, &c, 3).matches("@@ -").count(), 1);
        assert_eq!(unified("a", "b", &a, &a, 3), "");
        assert_eq!(unified("a", "b", &Vec::<String>::new(), &["x".to_string()], 3), "--- a\n+++ b\n@@ -0,0 +1 @@\n+x\n");
    }

    /// The longest common subsequence of lines: the fewest lines a diff can
    /// add and remove is `a.len() + b.len()` less twice this.
    fn lcs(a: &[&str], b: &[&str]) -> usize {
        let mut t = vec![vec![0; b.len() + 1]; a.len() + 1];
        for i in 1..=a.len() {
            for j in 1..=b.len() {
                t[i][j] = if a[i - 1] == b[j - 1] { t[i - 1][j - 1] + 1 } else { t[i - 1][j].max(t[i][j - 1]) };
            }
        }
        t[a.len()][b.len()]
    }

    /// `a` with the unified diff `u` applied, as `git apply` reads it: the
    /// counts in each `@@` line, the context and removed lines checked
    /// against `a`, and where each hunk starts in the new text.
    fn patch(a: &[&str], u: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut ai = 0;
        let mut body = u.lines().skip(2).peekable();
        let range = |s: &str| -> (usize, usize) {
            let (start, len) = s.split_once(',').map_or((s, 1), |(x, n)| (x, n.parse().unwrap()));
            let start: usize = start.parse().unwrap();
            (if len == 0 { start } else { start - 1 }, len)
        };
        while let Some(head) = body.next() {
            let mid = head.strip_prefix("@@ -").and_then(|h| h.strip_suffix(" @@")).unwrap_or_else(|| panic!("not a hunk: {head:?}"));
            let (old, new) = mid.split_once(" +").unwrap();
            let ((o0, olen), (n0, nlen)) = (range(old), range(new));
            assert!(o0 >= ai, "hunks out of order: {u:?}");
            out.extend(a[ai..o0].iter().map(|s| s.to_string()));
            assert_eq!(out.len(), n0, "the new start of {head:?} in {u:?}");
            ai = o0;
            let (mut seen_old, mut seen_new) = (0, 0);
            while body.peek().is_some_and(|l| !l.starts_with("@@ ")) {
                let l = body.next().unwrap();
                let (mark, text) = l.split_at(1);
                if mark != "+" {
                    assert_eq!(a.get(ai), Some(&text), "{head:?} in {u:?}");
                    ai += 1;
                    seen_old += 1;
                }
                if mark != "-" {
                    out.push(text.to_string());
                    seen_new += 1;
                }
            }
            assert_eq!((seen_old, seen_new), (olen, nlen), "the counts of {head:?} in {u:?}");
        }
        out.extend(a[ai..].iter().map(|s| s.to_string()));
        out
    }

    /// Every pair of texts of up to 4 lines from three (#156: what a model
    /// checker would try, in milliseconds). The changes are in order, none
    /// empty, with alike lines between two of them, and turn one text into
    /// the other with the fewest lines added and removed. Given up early
    /// (`max_d` 0 to 2) they still turn one into the other. The unified
    /// diff, read as `git apply` reads it, gives the other text back with
    /// any context: the deep fog's diff goes to `git apply` (#123).
    #[test]
    fn every_small_pair() {
        let texts: Vec<Vec<&str>> = (0..=4u32).flat_map(|n| (0..3usize.pow(n)).map(move |k| (0..n).map(|i| ["a", "b", ""][k / 3usize.pow(i) % 3]).collect())).collect();
        assert_eq!(texts.len(), 121);
        let want = |b: &[&str]| b.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for a in &texts {
            for b in &texts {
                for (max_d, c) in [(usize::MAX, diff(a, b)), (0, diff_limited(a, b, 0)), (1, diff_limited(a, b, 1)), (2, diff_limited(a, b, 2))] {
                    assert!(c.iter().all(|c| c.a0 <= c.a1 && c.b0 <= c.b1 && c.a1 <= a.len() && c.b1 <= b.len() && (c.a0 < c.a1 || c.b0 < c.b1)), "{a:?} -> {b:?}: {c:?}");
                    assert!(c.windows(2).all(|w| w[0].a1 < w[1].a0 && w[1].a0 - w[0].a1 == w[1].b0 - w[0].b1), "{a:?} -> {b:?}: {c:?}");
                    assert_eq!(apply(a, b, &c), want(b), "{a:?} -> {b:?} (max_d {max_d})");
                    if max_d == usize::MAX {
                        let (added, removed) = stats(&c);
                        assert_eq!(added + removed, a.len() + b.len() - 2 * lcs(a, b), "{a:?} -> {b:?}: {c:?}");
                    }
                }
                for context in [0, 1, 3] {
                    assert_eq!(patch(a, &unified("a", "b", a, b, context)), want(b), "{a:?} -> {b:?}, context {context}");
                }
            }
        }
    }

    #[test]
    fn limited() {
        // Past the limit, the lines between the alike ends are one change.
        let a: Vec<String> = (0..50).map(|i| format!("{i}")).collect();
        let mut b = a.clone();
        for i in (5..45).step_by(4) {
            b[i] = "x".into();
        }
        assert_eq!(diff_limited(&a, &b, 4), vec![Change { a0: 5, a1: 42, b0: 5, b1: 42 }]);
        assert_eq!(diff_limited(&a, &b, 100).len(), 10);
    }
}
