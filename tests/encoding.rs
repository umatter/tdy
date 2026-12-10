//! An encoding nothing in the file states is a guess, and a guess is said.
//!
//! A file that is valid UTF-8, or UTF-16 by its byte order mark, states its
//! encoding. Anything else is chosen by a statistical detector. Before
//! 0.5.1 that choice was never mentioned, and when the sample happened to be
//! ASCII it was not even recorded: every execution guessed again. The paired
//! study found the consequence on a real file (tidytuesday 2019-05-14, the
//! Nobel publication records): a CSV that is ASCII but for a few corrupt
//! bytes was read as Shift_JIS, under which `\x8c_` is one kanji — the
//! underscore that is in the file was not in the value, and nothing said so.

use std::path::{Path, PathBuf};

use tdy::config::Limits;
use tdy::fit::{fit, review_reasons};
use tdy::spec::Extraction;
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

const SQL: &str = "CREATE TABLE t (id BIGINT NOT NULL, journal TEXT) WITH (files = 'm.csv');";

fn pair(bytes: &[u8]) -> (tempfile::TempDir, PathBuf, Target) {
    let d = tempfile::TempDir::new().unwrap();
    let f = d.path().join("m.csv");
    std::fs::write(&f, bytes).unwrap();
    std::fs::write(d.path().join("t.tdy.sql"), SQL).unwrap();
    (d, f, Target::parse(SQL).unwrap())
}

fn encoding_of(spec: &tdy::spec::ParseSpec) -> Option<String> {
    match &spec.extraction {
        Extraction::Delimited { encoding, .. } => encoding.clone(),
        other => panic!("expected a delimited extraction, got {other:?}"),
    }
}

/// The reduction of the Nobel row: ASCII, then the corrupt run the source
/// holds, ending in the ASCII bytes `_r krebsforschung`.
fn corrupt_ascii() -> Vec<u8> {
    let mut b = b"id,journal\n1,journal of biological chemistry\n2,nature\n3,science\n4,zeitschrift fu".to_vec();
    for _ in 0..2 {
        b.extend_from_slice(b"\xed\xeb\xed\x8b\xed\xab\xed_\xed\xeb\xed\x8b\xed\xab\x8c_");
    }
    b.extend_from_slice(b"r krebsforschung\n");
    b
}

/// A multi-byte guess can turn ASCII into half of another character, so the
/// member waits on a person, and the reason names the encoding.
#[test]
fn a_multibyte_guess_waits_on_a_person() {
    let (d, f, t) = pair(&corrupt_ascii());
    let fitted = fit(&f, &t, Limits::default()).expect("the file fits mechanically");
    let enc = encoding_of(&fitted.spec).expect("the guess is recorded in the plan");
    assert!(tdy::sniff::is_multibyte_guess(&enc), "this file is what the detector reads as a CJK encoding: {enc}");
    let reasons = review_reasons(&fitted.spec);
    assert!(
        reasons.iter().any(|r| r.contains(&enc) && r.contains("nothing in the file states")),
        "{reasons:?}"
    );
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(out.contains("REVIEW") && out.contains(&enc), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*) FROM dataset('t.tdy.sql')"]);
    assert!(!ok, "an unaccepted guess must not be queried: {out}");
}

/// Pinned by a person to a one-byte-per-character encoding, the same file
/// keeps every ASCII byte and asks nothing.
#[test]
fn a_pinned_single_byte_encoding_keeps_the_ascii_and_asks_nothing() {
    let (d, f, t) = pair(&corrupt_ascii());
    let mut spec = fit(&f, &t, Limits::default()).unwrap().spec;
    if let Extraction::Delimited { encoding, .. } = &mut spec.extraction {
        *encoding = Some("windows-1252".into());
    }
    assert!(review_reasons(&spec).is_empty(), "{:?}", review_reasons(&spec));
    let batches = tdy::engine::execute_batches(&spec, &f, Limits::default()).unwrap();
    let text = datafusion::arrow::util::pretty::pretty_format_batches(&batches).unwrap().to_string();
    assert!(text.contains("_r krebsforschung"), "{text}");
    drop(d);
}

/// A late Windows-1252 byte past the sample: the guess is made from the
/// whole file when the plan is written, recorded, and shown — with no review,
/// since a single-byte reading leaves every ASCII byte alone.
#[test]
fn a_single_byte_guess_is_recorded_and_noted() {
    let mut b = b"id,journal\n".to_vec();
    for i in 0..4000 {
        b.extend_from_slice(format!("{i},plain ascii line number {i}\n").as_bytes());
    }
    b.extend_from_slice(b"4000,Gr\xfc\xdfe\n");
    let (d, f, t) = pair(&b);
    let fitted = fit(&f, &t, Limits::default()).unwrap();
    assert_eq!(encoding_of(&fitted.spec).as_deref(), Some("windows-1252"));
    assert!(review_reasons(&fitted.spec).is_empty());
    assert!(
        fitted.notes.iter().any(|n| n.starts_with(tdy::sniff::ENCODING_GUESSED) && n.contains("windows-1252")),
        "{:?}",
        fitted.notes
    );
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("encoding guessed: ") && !out.contains("REVIEW"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT journal FROM dataset('t.tdy.sql') WHERE id = 4000"]);
    assert!(ok && out.contains("Grüße"), "{out}");
}

/// Valid UTF-8 states itself: no encoding note, however late the first
/// non-ASCII character comes.
#[test]
fn valid_utf8_is_not_a_guess() {
    let mut b = b"id,journal\n".to_vec();
    for i in 0..4000 {
        b.extend_from_slice(format!("{i},plain ascii line number {i}\n").as_bytes());
    }
    b.extend_from_slice("4000,Grüße\n".as_bytes());
    let (_d, f, t) = pair(&b);
    let fitted = fit(&f, &t, Limits::default()).unwrap();
    assert!(!fitted.notes.iter().any(|n| n.starts_with(tdy::sniff::ENCODING_GUESSED)), "{:?}", fitted.notes);
    assert!(review_reasons(&fitted.spec).is_empty());
}

/// tdy's own plan from before, which left the encoding unset on a file that
/// is not UTF-8, is planned again at the next fit instead of being reused.
#[test]
fn an_old_plan_with_no_encoding_is_planned_again() {
    let mut b = b"id,journal\n".to_vec();
    for i in 0..4000 {
        b.extend_from_slice(format!("{i},plain ascii line number {i}\n").as_bytes());
    }
    b.extend_from_slice(b"4000,Gr\xfc\xdfe\n");
    let (d, _f, _t) = pair(&b);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let sidecar = d.path().join("m.csv.tdy.toml");
    let text = std::fs::read_to_string(&sidecar).unwrap();
    assert!(text.contains("encoding = \"windows-1252\""), "{text}");
    // What 0.5.0 wrote: the same plan without the line (and still tdy's own:
    // re-stamping it would mark it hand-written, which is a person's to keep).
    let old: String = text.lines().filter(|l| !l.starts_with("encoding = ")).map(|l| format!("{l}\n")).collect();
    std::fs::write(&sidecar, old).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("(existing spec)"), "{out}");
    assert!(std::fs::read_to_string(&sidecar).unwrap().contains("encoding = \"windows-1252\""));
}
