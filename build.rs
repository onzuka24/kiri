//! `kiri --version` shows the commit it was built from (#66). This passes
//! `git rev-parse --short HEAD` to the build in `KIRI_COMMIT`, with `-dirty`
//! when `git status --porcelain` lists changes in the files that make the
//! binary. Without git (a tarball, or no `git` on the PATH), `KIRI_COMMIT` is
//! empty and the version stands alone. No crates: only `std` and `git`.
//!
//! It also lists the help's files (#94, `doc/{ja,en}/*.md`) for
//! `builtin::help` to `include_str!`: a file added there is in the next
//! build without a list to keep.
//!
//! Cargo runs this again only when HEAD moves (a commit, a checkout, a pull)
//! or a file of the binary changes (which rebuilds kiri anyway), not on every
//! build.

use std::path::Path;
use std::process::Command;

/// The files and directories that make the binary: `-dirty` looks only at
/// these, and a change in them runs this again.
const SOURCES: [&str; 5] = ["src", "doc", "build.rs", "Cargo.toml", "Cargo.lock"];

/// The first line of what `git {args}` prints, if it succeeds.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").to_string())
}

/// `$OUT_DIR/help_docs.rs`: `(language, file, text)` of each help file, in
/// the order of their names.
fn help_docs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut items = Vec::new();
    for lang in ["en", "ja"] {
        let Ok(dir) = std::fs::read_dir(root.join("doc").join(lang)) else { continue };
        let mut files: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            items.push(format!("    ({lang:?}, {name:?}, include_str!({:?})),\n", f.display().to_string()));
        }
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join("help_docs.rs");
    let text = format!("&[\n{}]\n", items.concat());
    if std::fs::read_to_string(&out).ok().as_deref() != Some(&text) {
        std::fs::write(&out, text).expect("OUT_DIR is writable");
    }
}

fn main() {
    for s in SOURCES {
        if Path::new(s).exists() {
            println!("cargo:rerun-if-changed={s}");
        }
    }
    help_docs();
    // Only the repository whose top is this package: a tarball unpacked in
    // another repository must not show that repository's commit.
    let commit = match git(&["rev-parse", "--show-prefix"]) {
        Some(prefix) if prefix.is_empty() => git(&["rev-parse", "--short", "HEAD"]).filter(|c| !c.is_empty()),
        _ => None,
    };
    let Some(commit) = commit else {
        println!("cargo:rustc-env=KIRI_COMMIT=");
        return;
    };
    // HEAD names the branch; the branch's file (or packed-refs) moves with
    // each commit. `--git-path` also finds them in a worktree. A file that
    // does not exist would make Cargo run this on every build, so the refs
    // directory stands in for a branch that is only in packed-refs.
    let mut watch = vec![git(&["rev-parse", "--git-path", "HEAD"])];
    watch.push(git(&["rev-parse", "--git-path", "packed-refs"]));
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        let file = git(&["rev-parse", "--git-path", &branch]);
        match file {
            Some(f) if Path::new(&f).exists() => watch.push(Some(f)),
            _ => watch.push(git(&["rev-parse", "--git-path", "refs/heads"])),
        }
    }
    for p in watch.into_iter().flatten() {
        if Path::new(&p).exists() {
            println!("cargo:rerun-if-changed={p}");
        }
    }
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(SOURCES);
    let dirty = git(&status).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=KIRI_COMMIT={commit}{}", if dirty { "-dirty" } else { "" });
}
