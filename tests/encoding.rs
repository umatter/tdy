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

// ---------------------------------------------------------------------------
// A declared encoding: WITH (encoding = '…')
// ---------------------------------------------------------------------------

/// A pile under `with`, its files given as (name, bytes).
fn pile(with: &str, files: &[(&str, &[u8])]) -> (tempfile::TempDir, Target) {
    let d = tempfile::TempDir::new().unwrap();
    for (name, bytes) in files {
        std::fs::write(d.path().join(name), bytes).unwrap();
    }
    let sql = format!("CREATE TABLE t (id BIGINT NOT NULL, journal TEXT) WITH (files = '*.csv'{with});");
    std::fs::write(d.path().join("t.tdy.sql"), &sql).unwrap();
    (d, Target::parse(&sql).unwrap())
}

fn redeclare(d: &Path, with: &str) {
    let sql = format!("CREATE TABLE t (id BIGINT NOT NULL, journal TEXT) WITH (files = '*.csv'{with});");
    std::fs::write(d.join("t.tdy.sql"), sql).unwrap();
}

/// The file a detector reads as a CJK encoding, under a declaration: read as
/// declared, every ASCII byte kept, and nobody asked — the reviewed
/// `.tdy.sql` is the claim, and the bytes were checked against it.
#[test]
fn a_declared_encoding_replaces_the_guess_and_its_review() {
    let (d, t) = pile(", encoding = 'windows-1252'", &[("m.csv", &corrupt_ascii())]);
    let f = d.path().join("m.csv");
    let fitted = fit(&f, &t, Limits::default()).expect("fits");
    assert_eq!(encoding_of(&fitted.spec).as_deref(), Some("windows-1252"));
    assert!(tdy::fit::review_reasons_for(&fitted.spec, &t).is_empty());
    assert!(!fitted.notes.iter().any(|n| n.starts_with(tdy::sniff::ENCODING_GUESSED)), "{:?}", fitted.notes);
    assert!(
        fitted.notes.iter().any(|n| tdy::sniff::declared_label(n) == Some("windows-1252")),
        "{:?}",
        fitted.notes
    );
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW") && !out.contains("encoding"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT journal FROM dataset('t.tdy.sql') WHERE id = 4"]);
    assert!(ok && out.contains("_r krebsforschung"), "{out}");
}

/// A declared multi-byte encoding is a person's claim too: read, no review.
#[test]
fn a_declared_multibyte_encoding_asks_nothing() {
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("id,journal\n1,日本語の雑誌\n");
    let (d, t) = pile(", encoding = 'shift_jis'", &[("m.csv", &bytes)]);
    let fitted = fit(&d.path().join("m.csv"), &t, Limits::default()).expect("fits");
    assert_eq!(encoding_of(&fitted.spec).as_deref(), Some("shift_jis"));
    assert!(!review_reasons(&fitted.spec).is_empty(), "undeclared, the same spec would wait");
    assert!(tdy::fit::review_reasons_for(&fitted.spec, &t).is_empty());
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT journal FROM dataset('t.tdy.sql')"]);
    assert!(ok && out.contains("日本語の雑誌"), "{out}");
}

/// The declaration replaces a guess, not a fact. In one pile: a file that is
/// valid UTF-8 keeps UTF-8 and says so, an ASCII file and a legacy file are
/// read as declared, and a UTF-16 file is read by its byte order mark.
#[test]
fn a_file_that_states_its_encoding_keeps_it() {
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend("id,journal\n4,Zürich\n".encode_utf16().flat_map(u16::to_le_bytes));
    let (d, t) = pile(
        ", encoding = 'windows-1252'",
        &[
            ("a_utf8.csv", "id,journal\n1,Zürich\n".as_bytes()),
            ("b_legacy.csv", b"id,journal\n2,Z\xfcrich\n"),
            ("c_ascii.csv", b"id,journal\n3,Zurich\n"),
            ("d_utf16.csv", &utf16),
        ],
    );
    let read = |name: &str| fit(&d.path().join(name), &t, Limits::default()).expect(name);
    let a = read("a_utf8.csv");
    assert_eq!(encoding_of(&a.spec).as_deref(), Some("utf-8"));
    assert!(
        a.notes.iter().any(|n| tdy::sniff::is_encoding_exception_note(n) && n.contains("valid UTF-8")),
        "{:?}",
        a.notes
    );
    for name in ["b_legacy.csv", "c_ascii.csv"] {
        let m = read(name);
        assert_eq!(encoding_of(&m.spec).as_deref(), Some("windows-1252"), "{name}");
        assert!(!m.notes.iter().any(|n| tdy::sniff::is_encoding_exception_note(n)), "{name}: {:?}", m.notes);
    }
    let u = read("d_utf16.csv");
    assert_eq!(encoding_of(&u.spec).as_deref(), Some("utf-16le"));
    assert!(u.notes.iter().any(|n| n.contains("UTF-16")), "{:?}", u.notes);

    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert_eq!(out.matches("is read as UTF-8, not as windows-1252").count(), 1, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*) AS n FROM dataset('t.tdy.sql') WHERE journal = 'Zürich'"]);
    assert!(ok && out.contains("| 3 |"), "{out}");
}

/// A member that is not text in the declared encoding is refused, naming
/// where — the executor would have written U+FFFD and gone on.
#[test]
fn a_member_that_is_not_text_in_the_declared_encoding_is_refused() {
    let legacy: &[u8] = b"id,journal\n1,Z\xfcrich\n";
    for (with, bytes, says) in [
        (", encoding = 'utf-8'", legacy, "is not valid UTF-8 (first at byte 14)"),
        (", encoding = 'shift_jis'", b"id,journal\n1,caf\xff\n" as &[u8], "not text in it (near byte 16)"),
        (", encoding = 'windows-1252'", b"\xef\xbb\xbfid,journal\n1,Z\xfcrich\n" as &[u8], "byte order mark"),
    ] {
        let (d, t) = pile(with, &[("m.csv", bytes)]);
        let e = fit(&d.path().join("m.csv"), &t, Limits::default()).expect_err(with);
        assert!(matches!(e, tdy::fit::FitError::Declared(_)), "{with}: {e}");
        assert!(format!("{e}").contains(says), "{with}: {e}");
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok && out.contains(says), "{with}: {out}");
        assert!(!d.path().join("t.tdy.lock").exists(), "{with}: no lock for a refused pile");
    }
}

/// The declaration is enforced, not advised: a spec that leaves the encoding
/// to a guess, or names another legacy one, does not conform. UTF-8 does —
/// which members are UTF-8 only their bytes say.
#[test]
fn conformance_holds_a_spec_to_the_declared_encoding() {
    let (d, t) = pile(", encoding = 'windows-1252'", &[("m.csv", b"id,journal\n1,Z\xfcrich\n")]);
    let spec = fit(&d.path().join("m.csv"), &t, Limits::default()).unwrap().spec;
    let with = |e: Option<&str>| {
        let mut s = spec.clone();
        if let Extraction::Delimited { encoding, .. } = &mut s.extraction {
            *encoding = e.map(str::to_string);
        }
        tdy::conform::conforms(&s, &t)
    };
    assert!(with(Some("windows-1252")).is_ok());
    assert!(with(Some("latin1")).is_ok(), "another label of the declared encoding");
    assert!(with(Some("utf-8")).is_ok());
    for other in [None, Some("iso-8859-2")] {
        let e = with(other).expect_err("contradicts");
        assert!(
            e.iter().any(|m| matches!(m, tdy::conform::Mismatch::Encoding { .. })),
            "{other:?}: {e:?}"
        );
    }
    // A workbook is not spoken about.
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/umsatz.xlsx");
    let sample = tdy::sample::build(&book, 16 * 1024, Limits::default()).unwrap();
    let xl = tdy::sniff::sniff(&book, &sample, Limits::default()).unwrap().spec;
    let mismatches = tdy::conform::conforms(&xl, &t).err().unwrap_or_default();
    assert!(!mismatches.iter().any(|m| matches!(m, tdy::conform::Mismatch::Encoding { .. })), "{mismatches:?}");
    // And the declaration is part of what the proofs are about.
    let plain = Target::parse("CREATE TABLE t (id BIGINT NOT NULL, journal TEXT) WITH (files = '*.csv');").unwrap();
    assert_ne!(tdy::lockfile::target_hash(&t), tdy::lockfile::target_hash(&plain));
}

/// Declared, retracted, declared again: each time tdy's own plan is made
/// anew, under both plan storages — a plan that still conforms must not go
/// on reading the text as nobody now says.
#[test]
fn a_changed_declaration_plans_the_member_again() {
    for plans in ["", ", plans = 'lock'"] {
        let (d, _) = pile(plans, &[("m.csv", &corrupt_ascii())]);
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && out.contains("REVIEW"), "{plans}: undeclared, the guess waits: {out}");

        redeclare(d.path(), &format!("{plans}, encoding = 'windows-1252'"));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && !out.contains("REVIEW") && !out.contains("(existing spec)"), "{plans}: {out}");
        let (ok, out) = tdy_in(d.path(), &["query", "SELECT journal FROM dataset('t.tdy.sql') WHERE id = 4"]);
        assert!(ok && out.contains("_r krebsforschung"), "{plans}: {out}");
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && out.contains("(existing spec)"), "{plans}: unchanged, the plan is reused: {out}");

        redeclare(d.path(), plans);
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && out.contains("REVIEW") && !out.contains("(existing spec)"), "{plans}: retracted: {out}");
    }
}

/// A person's sidecar is theirs: under a declaration it is held to
/// conformance and never re-planned.
#[test]
fn a_hand_written_sidecar_contradicting_the_declaration_is_named() {
    let (d, _) = pile("", &[("m.csv", b"id,journal\n1,Z\xfcrich\n")]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let sidecar = d.path().join("m.csv.tdy.toml");
    let text = std::fs::read_to_string(&sidecar).unwrap();
    assert!(text.contains("encoding = \"windows-1252\""), "{text}");
    std::fs::write(&sidecar, text.replace("encoding = \"windows-1252\"", "encoding = \"iso-8859-2\"")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["validate", "m.csv", "--stamp"]);
    assert!(ok, "{out}");
    redeclare(d.path(), ", encoding = 'windows-1252'");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("CONTRADICTS") && out.contains("encoding = 'windows-1252'"), "{out}");
}

/// Tables stacked in one text file are framed block by block, and each block
/// is read as declared — judged on the file's bytes, not the block's, so an
/// ASCII block of a legacy file is not left to a guess.
#[test]
fn stacked_blocks_are_read_as_declared() {
    let bytes: &[u8] = b"id,journal\n1,nature\n2,science\n3,cell\n\n\nid,journal\n4,Z\xfcrcher Zeitung\n5,\xa1Hola!\n6,lancet\n";
    let (d, _) = pile(", encoding = 'windows-1252'", &[("m.csv", bytes)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql", "--accept", "m.csv#1"]);
    assert!(ok && out.contains("m.csv#2") && !out.contains("encoding guessed"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql", "--accept", "m.csv#2"]);
    assert!(ok, "{out}");
    for n in 1..=2 {
        let text = std::fs::read_to_string(d.path().join(format!("m.csv#{n}.tdy.toml"))).unwrap();
        assert!(text.contains("encoding = \"windows-1252\""), "block {n}: {text}");
    }
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT journal FROM dataset('t.tdy.sql') WHERE id IN (4, 5)"]);
    assert!(ok && out.contains("Zürcher Zeitung") && out.contains("¡Hola!"), "{out}");
}
