//! `kiri --version` shows the commit it was built from (#66). This passes
//! `git rev-parse --short HEAD` to the build in `KIRI_COMMIT`, with `-dirty`
//! when `git status --porcelain` lists changes in the files that make the
//! binary. Without git (a tarball, or no `git` on the PATH), `KIRI_COMMIT` is
//! empty and the version stands alone. No crates: only `std` and `git`.
//!
//! Cargo runs this again only when HEAD moves (a commit, a checkout, a pull)
//! or a file of the binary changes (which rebuilds kiri anyway), not on every
//! build.

use std::path::Path;
use std::process::Command;

/// The files and directories that make the binary: `-dirty` looks only at
/// these, and a change in them runs this again.
const SOURCES: [&str; 4] = ["src", "build.rs", "Cargo.toml", "Cargo.lock"];

/// The first line of what `git {args}` prints, if it succeeds.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").to_string())
}

fn main() {
    for s in SOURCES {
        println!("cargo:rerun-if-changed={s}");
    }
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
