//! `OPTIONS(whitespace = 'keep')`: a TEXT column read exactly as written.
//!
//! Every cell is trimmed before anything else, and a cell that is then empty
//! is NULL. That is right for nearly every export and it is still a choice:
//! the paired study's cocktail recipes (tidytuesday 2020-05-26) hold 123
//! measures that are a lone line break, which the published table keeps as
//! values and tdy read as missing, with nothing to turn it off. The
//! declaration turns it off for one column; nothing infers it.

use std::path::{Path, PathBuf};

use tdy::config::Limits;
use tdy::conform::{conforms, Mismatch};
use tdy::fit::fit;
use tdy::target::Target;

fn tdy_in(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tdy"))
        .args(args)
        .current_dir(dir)
        .env("TDY_BACKEND", "none")
        .output()
        .expect("run tdy");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

/// A padded value with a trailing line break, a lone line break, an empty
/// cell, and an ordinary value.
const CSV: &str = "id,measure\n1,\" cubes\n\"\n4,2 oz\n2,\"\n\"\n3,\n";

fn sql(options: &str) -> String {
    format!("CREATE TABLE t (id BIGINT NOT NULL, measure TEXT{options}) WITH (files = 'm.csv');")
}

fn pair(sql: &str) -> (tempfile::TempDir, PathBuf, Target) {
    let d = tempfile::TempDir::new().unwrap();
    let f = d.path().join("m.csv");
    std::fs::write(&f, CSV).unwrap();
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    (d, f, Target::parse(sql).unwrap_or_else(|e| panic!("target must parse: {e:#}")))
}

const Q: &str = "SELECT id, measure IS NULL AS missing, length(measure) AS len FROM dataset('t.tdy.sql') ORDER BY id";

/// Undeclared, nothing changes: cells are trimmed and a whitespace-only cell
/// is NULL.
#[test]
fn undeclared_cells_are_trimmed() {
    let (d, _f, _t) = pair(&sql(""));
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", Q, "--format", "csv"]);
    assert!(ok, "{out}");
    assert!(out.contains("1,false,5\n2,true,\n3,true,\n4,false,4"), "{out}");
}

/// Declared, the column is read as written: the padding and the line break
/// stay, the lone line break is a value, and the empty cell is still NULL.
#[test]
fn declared_cells_are_read_as_written() {
    let (d, f, t) = pair(&sql(" OPTIONS(whitespace = 'keep')"));
    let fitted = fit(&f, &t, Limits::default()).unwrap();
    let col = fitted.spec.columns.iter().find(|c| c.name == "measure").unwrap();
    assert!(col.parse.keep_whitespace);
    assert!(conforms(&fitted.spec, &t).is_ok());
    assert!(tdy::fit::review_reasons_for(&fitted.spec, &t).is_empty());
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW"), "{out}");
    // Row 2 holds an id and a kept line break: two cells, not a footnote.
    assert!(!out.contains("one-cell rows"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", Q, "--format", "csv"]);
    assert!(ok, "{out}");
    assert!(out.contains("1,false,7\n2,false,1\n3,true,\n4,false,4"), "{out}");
}

/// The declaration is enforced in both directions, and changing it plans
/// tdy's own sidecar again.
#[test]
fn the_declaration_is_enforced_both_ways() {
    let keep = Target::parse(&sql(" OPTIONS(whitespace = 'keep')")).unwrap();
    let (d, f, plain) = pair(&sql(""));
    let trimmed = fit(&f, &plain, Limits::default()).unwrap().spec;
    let kept = fit(&f, &keep, Limits::default()).unwrap().spec;
    let whitespace = |r: Result<(), Vec<Mismatch>>| match r {
        Err(m) => m.into_iter().find_map(|m| match m {
            Mismatch::Whitespace { column, declared } => Some((column, declared)),
            _ => None,
        }),
        Ok(()) => None,
    };
    assert_eq!(whitespace(conforms(&trimmed, &keep)), Some(("measure".to_string(), true)));
    assert_eq!(whitespace(conforms(&kept, &plain)), Some(("measure".to_string(), false)));
    assert_ne!(tdy::lockfile::target_hash(&plain), tdy::lockfile::target_hash(&keep));

    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    std::fs::write(d.path().join("t.tdy.sql"), sql(" OPTIONS(whitespace = 'keep')")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("(existing spec)"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", Q, "--format", "csv"]);
    assert!(ok && out.contains("2,false,1"), "{out}");
    // And back.
    std::fs::write(d.path().join("t.tdy.sql"), sql("")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", Q, "--format", "csv"]);
    assert!(ok && out.contains("2,true,"), "{out}");
}

/// Refused where it would say nothing true.
#[test]
fn the_target_refuses_it_off_a_text_column() {
    let e = Target::parse("CREATE TABLE t (n BIGINT OPTIONS(whitespace = 'keep')) WITH (files = 'm.csv');")
        .unwrap_err()
        .to_string();
    assert!(e.contains("only applies to a TEXT column"), "{e}");
    let e = Target::parse("CREATE TABLE t (n TEXT OPTIONS(whitespace = 'trim')) WITH (files = 'm.csv');")
        .unwrap_err()
        .to_string();
    assert!(e.contains("The only one is 'keep'"), "{e}");
}

/// A sidecar is hand-editable: `keep_whitespace` on a typed column, or beside
/// `strip`, is refused by `validate`.
#[test]
fn a_spec_refuses_it_where_it_means_nothing() {
    let (_d, f, t) = pair(&sql(" OPTIONS(whitespace = 'keep')"));
    let mut spec = fit(&f, &t, Limits::default()).unwrap().spec;
    assert!(spec.validate().is_ok());
    spec.columns.iter_mut().find(|c| c.name == "measure").unwrap().parse.strip = Some("oz".into());
    let errs = spec.validate().unwrap_err();
    assert!(errs.iter().any(|e| e.contains("`keep_whitespace` and `strip`")), "{errs:?}");
    let mut spec = fit(&f, &t, Limits::default()).unwrap().spec;
    spec.columns.iter_mut().find(|c| c.name == "id").unwrap().parse.keep_whitespace = true;
    let errs = spec.validate().unwrap_err();
    assert!(errs.iter().any(|e| e.contains("only meaningful on a utf8 column")), "{errs:?}");
}
