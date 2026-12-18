//! The README's examples, run as a reader would paste them.
//!
//! An example that no longer does what the page says costs a reader the
//! first five minutes, and nothing else notices. So each one is run here as
//! it is printed, and what the README shows under it has to be what tdy
//! prints. The rules below are also the rules for writing an example:
//!
//! * A block fenced ```` ```sh ```` is run, by `sh`, in a directory that holds
//!   nothing but `testdata`. Blocks under one heading share that directory and
//!   run in order, as a reader following the section would. `~` is the same
//!   directory. A block fenced ```` ```bash ```` is shown only — an install
//!   line, a transcript cut from a longer session — and is not run.
//! * The plain ```` ``` ```` block directly under a ```` ```sh ```` block is
//!   its output, and there has to be one. Every line of it must be a line the
//!   commands print, in that order. Lines may be left out; none may differ.
//! * The quick start is one console session. Each block that begins `tdy> `
//!   is typed into `tdy console`, and the blocks up to the next such block
//!   are its output, compared the same way. There a line of `...` stands for
//!   lines left out and a line ending in ` ...` for one cut short. The block
//!   that shows `↑` is the statement before it, recalled. Each block is a
//!   console session of its own, since a batch stops at its first error and
//!   the quick start shows one on purpose.
//!
//! Not covered: the ```` ```bash ```` transcripts, the timings, and anything
//! that needs a model.
#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

struct Block {
    /// The line of README.md its opening fence is on.
    line: usize,
    tag: String,
    body: Vec<String>,
    /// The heading it stands under, and that heading's line.
    heading: (usize, String),
    /// Nothing but blank lines between the block before it and this one.
    follows: bool,
}

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The fenced blocks of README.md that start in the first column. (A block
/// indented into a list item is part of that item's prose.)
fn blocks() -> Vec<Block> {
    let text = std::fs::read_to_string(repo().join("README.md")).unwrap();
    let mut out = Vec::new();
    let mut heading = (0, String::new());
    let mut open: Option<Block> = None;
    let mut follows = false;
    for (i, l) in text.lines().enumerate() {
        match open.take() {
            Some(b) if l == "```" => {
                out.push(b);
                follows = true;
            }
            Some(mut b) => {
                b.body.push(l.to_string());
                open = Some(b);
            }
            None => {
                if let Some(tag) = l.strip_prefix("```") {
                    open = Some(Block {
                        line: i + 1,
                        tag: tag.to_string(),
                        body: Vec::new(),
                        heading: heading.clone(),
                        follows,
                    });
                } else if l.starts_with('#') {
                    heading = (i + 1, l.to_string());
                    follows = false;
                } else if !l.trim().is_empty() {
                    follows = false;
                }
            }
        }
    }
    assert!(open.is_none(), "README.md ends inside a code block");
    out
}

/// A directory to run a section in: empty but for the repository's
/// `testdata`, which the examples that use shipped files copy from.
fn workdir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(repo().join("testdata"), d.path().join("testdata")).unwrap();
    d
}

/// Run `script` with `sh` in `dir`, `typed` on its stdin, and return what it
/// prints: stdout and stderr through one pipe, so in the order a terminal
/// shows them.
fn run(dir: &Path, script: &str, typed: &str) -> String {
    let bin = Path::new(env!("CARGO_BIN_EXE_tdy")).parent().unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(format!("exec 2>&1\n{script}"))
        .current_dir(dir)
        .env("PATH", path)
        .env("HOME", dir)
        .env_remove("XDG_CONFIG_HOME")
        .env("TDY_BACKEND", "none")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(typed.as_bytes()).unwrap();
    String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into()
}

/// The first line of `shown` that `printed` does not hold, each line looked
/// for after the one before it.
fn first_missing<'a>(shown: &'a [String], printed: &str) -> Option<&'a str> {
    let mut printed = printed.lines().map(str::trim_end);
    for want in shown {
        let want = want.trim_end();
        if want.is_empty() || matches!(want.trim(), "..." | "…") {
            continue;
        }
        let found = match want.strip_suffix(" ...") {
            Some(head) => printed.any(|l| l.starts_with(head)),
            None => printed.any(|l| l == want),
        };
        if !found {
            return Some(want);
        }
    }
    None
}

fn complaint(line: usize, missing: &str, printed: &str) -> String {
    format!(
        "README.md:{line}: the output shown has this line, which is not printed (or not in this order):\n    {missing}\n  printed:\n{}",
        printed.lines().map(|l| format!("    {l}\n")).collect::<String>()
    )
}

#[test]
fn every_sh_block_prints_what_the_readme_shows_under_it() {
    let all = blocks();
    let mut dir: Option<(usize, tempfile::TempDir)> = None;
    let mut wrong = Vec::new();
    let mut ran = 0;
    for (i, b) in all.iter().enumerate() {
        if b.tag != "sh" {
            continue;
        }
        if dir.as_ref().map(|(h, _)| *h) != Some(b.heading.0) {
            dir = Some((b.heading.0, workdir()));
        }
        let Some(shown) = all.get(i + 1).filter(|n| n.tag.is_empty() && n.follows) else {
            wrong.push(format!(
                "README.md:{}: a ```sh block is run by tests/readme.rs and needs its output in a plain ``` block directly under it (fence it ```bash if it is not meant to be run)",
                b.line
            ));
            continue;
        };
        let printed = run(dir.as_ref().unwrap().1.path(), &b.body.join("\n"), "");
        if let Some(missing) = first_missing(&shown.body, &printed) {
            wrong.push(complaint(shown.line, missing, &printed));
        }
        ran += 1;
    }
    assert!(ran > 0, "README.md has no ```sh block: nothing was checked");
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_quick_start_replays_in_the_console() {
    let section: Vec<Block> = blocks().into_iter().filter(|b| b.heading.1 == "## Quick start").collect();
    let typed_here = |b: &Block| b.tag.is_empty() && b.body.first().is_some_and(|l| l.starts_with("tdy> "));

    // The quick start's own `cp testdata/drifting_exports/2025-* ~/sales`,
    // less the sidecars other suites leave beside those files in a working
    // tree (git ignores them, so a clone has none).
    let d = workdir();
    for e in std::fs::read_dir(repo().join("testdata/drifting_exports")).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("2025-") && !name.ends_with(".tdy.toml") {
            std::fs::copy(e.path(), d.path().join(&name)).unwrap();
        }
    }

    let mut wrong = Vec::new();
    let mut before = String::new();
    let mut turns = 0;
    let mut i = 0;
    while i < section.len() {
        let b = &section[i];
        i += 1;
        if !typed_here(b) {
            continue;
        }
        let mut typed: String =
            b.body.iter().map(|l| format!("{}\n", l.strip_prefix("tdy> ").unwrap_or(l))).collect();
        if typed.contains('↑') {
            // Overwriting a target takes the statement twice in one session,
            // and each block here is a session of its own.
            typed = format!("{before}{before}");
        }
        let mut shown = Vec::new();
        while i < section.len() && !typed_here(&section[i]) {
            shown.extend(section[i].body.iter().cloned());
            i += 1;
        }
        let printed = run(d.path(), "tdy console", &typed);
        if let Some(missing) = first_missing(&shown, &printed) {
            wrong.push(complaint(b.line, missing, &printed));
        }
        before = typed;
        turns += 1;
    }
    assert!(turns > 0, "README.md has no `tdy> ` block under `## Quick start`: nothing was checked");
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
