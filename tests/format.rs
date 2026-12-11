//! Two things a target can say with the word `format`.
//!
//! On a DATE or TIMESTAMP column, `OPTIONS(format = '…')` names the strftime
//! layout the column is written in. `fit` tries a fixed list of layouts by
//! itself, and Twitter's `Tue Aug 01 16:23:56 +0000 2017` is on nobody's
//! list; the declared layouts replace that list for the column and are what
//! a member's column may be read with.
//!
//! On the target, `WITH (format = 'json')` says what a member that is not a
//! workbook is read as, in place of the guess from its file name. The paired
//! study's `tweet_json.txt` holds one JSON record per line and was read as a
//! delimited file of 397 columns.

use std::path::Path;

use tdy::config::Limits;
use tdy::conform::Mismatch;
use tdy::fit::fit;
use tdy::spec::{DType, Extraction};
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

/// A directory holding `files` and the target `sql` as `t.tdy.sql`.
fn pile(sql: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, Target) {
    let d = tempfile::TempDir::new().unwrap();
    for (name, text) in files {
        std::fs::write(d.path().join(name), text).unwrap();
    }
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    (d, Target::parse(sql).unwrap())
}

fn redeclare(d: &Path, sql: &str) {
    std::fs::write(d.join("t.tdy.sql"), sql).unwrap();
}

fn refused(sql: &str) -> String {
    match Target::parse(sql) {
        Ok(_) => panic!("accepted: {sql}"),
        Err(e) => format!("{e:#}"),
    }
}

// ---------------------------------------------------------------------------
// A column's format
// ---------------------------------------------------------------------------

const TWEETS_CSV: &str = "id,at\n1,Tue Aug 01 16:23:56 +0000 2017\n2,Wed Aug 02 01:00:00 +0200 2017\n";

fn tweets_sql(options: &str, with: &str) -> String {
    format!(
        "CREATE TABLE t (id BIGINT NOT NULL, at TIMESTAMP WITH TIME ZONE NOT NULL{options}) \
         WITH (files = '*.csv', timezone = 'UTC'{with});"
    )
}

const TWITTER: &str = " OPTIONS(format = '%a %b %d %H:%M:%S %z %Y')";

/// Undeclared, the layout is not one `fit` tries and the column is a gap.
/// Declared, it is read — each value's own offset deciding its instant —
/// with a note and nothing to accept.
#[test]
fn a_declared_format_reads_a_layout_fit_does_not_try() {
    let (d, t) = pile(&tweets_sql("", ""), &[("m.csv", TWEETS_CSV)]);
    let f = d.path().join("m.csv");
    assert!(fit(&f, &t, Limits::default()).is_err(), "no layout tdy knows reads these");

    let sql = tweets_sql(TWITTER, "");
    redeclare(d.path(), &sql);
    let t = Target::parse(&sql).unwrap();
    let fitted = fit(&f, &t, Limits::default()).expect("fits as declared");
    let at = fitted.spec.columns.iter().find(|c| c.name == "at").unwrap();
    assert!(
        matches!(&at.dtype, DType::Timestamp { format, .. } if format == "%a %b %d %H:%M:%S %z %Y"),
        "{:?}",
        at.dtype
    );
    assert!(fitted.notes.iter().any(|n| n.contains("the format the target declares")), "{:?}", fitted.notes);
    assert!(tdy::fit::review_reasons_for(&fitted.spec, &t).is_empty());

    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW"), "{out}");
    let (ok, out) = tdy_in(
        d.path(),
        &["query", "SELECT to_char(at, '%Y-%m-%d %H:%M:%S') AS at FROM dataset('t.tdy.sql') ORDER BY id", "--format", "csv"],
    );
    assert!(ok, "{out}");
    // 01:00 at +02:00 on the 2nd is 23:00 UTC on the 1st.
    assert!(out.contains("2017-08-01 16:23:56") && out.contains("2017-08-01 23:00:00"), "{out}");
}

/// A declared layout replaces the ones tried unasked: an ISO column under
/// another declaration is a gap, and the gap names the layout that reads it.
/// Declaring both reads a pile that writes the column two ways.
#[test]
fn declared_formats_are_the_only_readings_tried() {
    let sql = |formats: &str| {
        format!("CREATE TABLE t (id BIGINT NOT NULL, d DATE NOT NULL OPTIONS({formats})) WITH (files = '*.csv');")
    };
    let files = [("a.csv", "id,d\n1,23 November 2021\n"), ("b.csv", "id,d\n2,2021-11-24\n")];
    let (d, t) = pile(&sql("format = '%d %B %Y'"), &files);
    assert!(fit(&d.path().join("a.csv"), &t, Limits::default()).is_ok());
    let gaps = match fit(&d.path().join("b.csv"), &t, Limits::default()) {
        Err(tdy::fit::FitError::Gaps(g)) => format!("{g:?}"),
        other => panic!("expected gaps, got {other:?}"),
    };
    assert!(gaps.contains("a declared format is the only reading tried"), "{gaps}");
    assert!(gaps.contains("add format = '%Y-%m-%d'"), "{gaps}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("add format = '%Y-%m-%d'"), "{out}");

    redeclare(d.path(), &sql("format = '%d %B %Y', format = '%Y-%m-%d'"));
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT min(d), max(d) FROM dataset('t.tdy.sql')", "--format", "csv"]);
    assert!(ok && out.contains("2021-11-23,2021-11-24"), "{out}");
}

/// Two declared layouts that read a value as two dates are as ambiguous as
/// two built-in ones, and `date_order` settles them the same way.
#[test]
fn two_declared_formats_that_disagree_are_a_gap_until_date_order_chooses() {
    let sql = |with: &str| {
        format!(
            "CREATE TABLE t (d DATE NOT NULL OPTIONS(format = '%d %m %Y', format = '%m %d %Y')) \
             WITH (files = '*.csv'{with});"
        )
    };
    let (d, t) = pile(&sql(""), &[("a.csv", "d,x\n03 04 2025,1\n")]);
    let f = d.path().join("a.csv");
    match fit(&f, &t, Limits::default()) {
        Err(tdy::fit::FitError::Gaps(g)) => {
            assert!(g.iter().any(|g| matches!(g, tdy::fit::Gap::AmbiguousFormat { .. })), "{g:?}")
        }
        other => panic!("expected an ambiguity, got {other:?}"),
    }
    let t = Target::parse(&sql(", date_order = 'mdy'")).unwrap();
    let fitted = fit(&f, &t, Limits::default()).expect("settled");
    assert!(matches!(&fitted.spec.columns[0].dtype, DType::Date { format } if format == "%m %d %Y"));
}

/// What a target would not enforce, or would read as something the
/// declaration does not say, it refuses.
#[test]
fn a_format_declaration_is_checked_when_the_target_is_parsed() {
    let col = |c: &str| format!("CREATE TABLE t ({c}) WITH (files = 'x.csv', timezone = '+01:00')");
    for (c, why) in [
        ("a TEXT OPTIONS(format = '%Y-%m-%d')", "format only applies to a DATE or TIMESTAMP column"),
        ("a DATE OPTIONS(format = '%Y-%m-%d', epoch = 'seconds')", "two different readings"),
        ("a DATE OPTIONS(format = '%d.%m.%y')", "declare the window too: year_pivot"),
        ("a DATE OPTIONS(format = '%d.%m.%Y', year_pivot = '30')", "no declared format reads one"),
        ("a TIMESTAMP OPTIONS(format = '%s')", "epoch = 'seconds'"),
        ("a TIMESTAMP OPTIONS(format = '%Y-%m-%d %H:%M %Z')", "does not resolve"),
        ("a TIMESTAMP OPTIONS(format = '%Y-%m-%d %H:%M %z')", "TIMESTAMP WITH TIME ZONE"),
        ("a DATE OPTIONS(format = '%Y-%m-%d %z')", "TIMESTAMP WITH TIME ZONE"),
        ("a DATE OPTIONS(format = '%Y')", "does not read a date"),
        ("a DATE OPTIONS(format = '%Y-%m-%Q')", "not a strftime format"),
        ("a DATE OPTIONS(format = '')", "no layout"),
        ("a DATE OPTIONS(format = '%Y/%m/%d', format = '%Y/%m/%d')", "the same format is set more than once"),
    ] {
        let e = refused(&col(c));
        assert!(e.contains(why), "{c}: {e}");
    }
    // What is accepted: a month and a year (the first of the month), a
    // two-digit year under a window, an offset on a zoned column.
    for c in [
        "a DATE OPTIONS(format = '%B %Y')",
        "a DATE OPTIONS(format = '%d.%m.%y', year_pivot = '30')",
        "a TIMESTAMP WITH TIME ZONE OPTIONS(format = '%d/%b/%Y:%H:%M:%S %z')",
        "a TIMESTAMP OPTIONS(format = '%Y%m%d%H%M%S')",
    ] {
        Target::parse(&col(c)).unwrap_or_else(|e| panic!("{c}: {e:#}"));
    }
}

/// A declared layout is enforced: a member's column read with another is a
/// mismatch, and the declaration is part of what the proofs are about.
#[test]
fn conformance_holds_a_column_to_its_declared_formats() {
    let sql = tweets_sql(TWITTER, "");
    let (d, t) = pile(&sql, &[("m.csv", TWEETS_CSV)]);
    let spec = fit(&d.path().join("m.csv"), &t, Limits::default()).unwrap().spec;
    assert!(tdy::conform::conforms(&spec, &t).is_ok());
    let mut other = spec.clone();
    for c in &mut other.columns {
        if let DType::Timestamp { format, .. } = &mut c.dtype {
            *format = "%Y-%m-%d %H:%M:%S".to_string();
        }
    }
    let e = tdy::conform::conforms(&other, &t).expect_err("another layout");
    assert!(e.iter().any(|m| matches!(m, Mismatch::Format { column, .. } if column == "at")), "{e:?}");
    assert!(e[0].message().contains("enforced"), "{}", e[0].message());
    let plain = Target::parse(&tweets_sql("", "")).unwrap();
    assert_ne!(tdy::lockfile::target_hash(&t), tdy::lockfile::target_hash(&plain));
}

/// Declared, retracted, declared otherwise: tdy's own plan is made anew each
/// time, under both plan storages. A retracted layout leaves a plan that
/// still conforms, and it must not go on reading as nobody now says.
#[test]
fn a_changed_format_declaration_plans_the_member_again() {
    for plans in ["", ", plans = 'lock'"] {
        let (d, _) = pile(&tweets_sql(TWITTER, plans), &[("m.csv", TWEETS_CSV)]);
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok, "{plans}: {out}");
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && out.contains("(existing spec)"), "{plans}: unchanged, the plan is reused: {out}");

        redeclare(d.path(), &tweets_sql("", plans));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok && out.contains("GAP") && !out.contains("(existing spec)"), "{plans}: retracted: {out}");

        redeclare(d.path(), &tweets_sql(" OPTIONS(format = '%Y-%m-%d %H:%M:%S %z')", plans));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok && out.contains("GAP") && out.contains("only reading tried"), "{plans}: another layout: {out}");
    }
}

/// A person's sidecar is theirs: it is held to the declaration and named,
/// never re-planned.
#[test]
fn a_hand_written_sidecar_reading_another_layout_contradicts() {
    let iso = "CREATE TABLE t (id BIGINT NOT NULL, d DATE NOT NULL) WITH (files = '*.csv');";
    let (d, _) = pile(iso, &[("m.csv", "id,d\n1,2021-11-23\n")]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["validate", "m.csv", "--stamp"]);
    assert!(ok, "{out}");
    redeclare(
        d.path(),
        "CREATE TABLE t (id BIGINT NOT NULL, d DATE NOT NULL OPTIONS(format = '%d %B %Y')) WITH (files = '*.csv');",
    );
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("CONTRADICTS") && out.contains("format = '%d %B %Y'"), "{out}");
}

/// The key of a declared wide reading is typed from header cells, and a
/// declared layout reads those as it reads a column's values.
#[test]
fn a_declared_format_reads_the_header_cells_of_a_wide_member() {
    let sql = "CREATE TABLE t (kanton TEXT NOT NULL, \
               monat DATE NOT NULL OPTIONS(from = 'header', format = '%b %Y'), \
               umsatz BIGINT OPTIONS(from = 'cells')) WITH (files = '*.csv');";
    let (d, _) = pile(sql, &[("w.csv", "kanton;Jan 2021;Feb 2021\nZH;10;20\nBE;30;40\n")]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(
        d.path(),
        &["query", "SELECT monat, sum(umsatz) FROM dataset('t.tdy.sql') GROUP BY monat ORDER BY monat", "--format", "csv"],
    );
    assert!(ok && out.contains("2021-01-01,40") && out.contains("2021-02-01,60"), "{out}");
}

// ---------------------------------------------------------------------------
// The file's format
// ---------------------------------------------------------------------------

const NDJSON: &str = "{\"id\": 1, \"name\": \"a, b\"}\n{\"id\": 2, \"name\": \"c\"}\n{\"id\": 3, \"name\": \"d\"}\n";

fn records_sql(files: &str, with: &str) -> String {
    format!("CREATE TABLE t (id BIGINT NOT NULL, name TEXT) WITH (files = '{files}'{with});")
}

/// One JSON record per line under a name that says nothing: read by its
/// name, it is a delimited file and binds no column. Declared, it is JSON.
#[test]
fn a_declared_json_format_replaces_the_guess_from_the_file_name() {
    let (d, t) = pile(&records_sql("*.txt", ""), &[("m.txt", NDJSON)]);
    let f = d.path().join("m.txt");
    assert!(fit(&f, &t, Limits::default()).is_err(), "read as delimited, nothing binds");

    let sql = records_sql("*.txt", ", format = 'json'");
    redeclare(d.path(), &sql);
    let t = Target::parse(&sql).unwrap();
    let fitted = fit(&f, &t, Limits::default()).expect("fits as JSON");
    assert!(matches!(fitted.spec.extraction, Extraction::Json { lines: true, .. }), "{:?}", fitted.spec.extraction);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*), sum(id), max(name) FROM dataset('t.tdy.sql')", "--format", "csv"]);
    assert!(ok && out.contains("3,6,d"), "{out}");
}

/// A document is JSON too, and its blank lines are not table boundaries:
/// under the declaration nothing is split.
#[test]
fn a_declared_json_document_is_not_split_at_blank_lines() {
    let doc = "[\n  {\"id\": 1, \"name\": \"a\"},\n\n  {\"id\": 2, \"name\": \"b\"},\n  {\"id\": 3, \"name\": \"c\"},\n\n  {\"id\": 4, \"name\": \"d\"},\n  {\"id\": 5, \"name\": \"e\"},\n  {\"id\": 6, \"name\": \"f\"}\n]\n";
    let (d, _) = pile(&records_sql("*.dat", ", format = 'json'"), &[("m.dat", doc)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("m.dat#"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*), sum(id) FROM dataset('t.tdy.sql')", "--format", "csv"]);
    assert!(ok && out.contains("6,21"), "{out}");
}

/// The other direction: rows of separated fields under a `.json` name.
#[test]
fn a_declared_delimited_format_reads_a_csv_named_json() {
    let (d, t) = pile(&records_sql("*.json", ""), &[("m.json", "id,name\n1,a\n2,b\n")]);
    assert!(fit(&d.path().join("m.json"), &t, Limits::default()).is_err(), "not JSON");
    redeclare(d.path(), &records_sql("*.json", ", format = 'delimited'"));
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*), sum(id) FROM dataset('t.tdy.sql')", "--format", "csv"]);
    assert!(ok && out.contains("2,3"), "{out}");
}

/// A member that is not what the declaration says is refused; it is never
/// read by its name instead.
#[test]
fn a_member_that_is_not_the_declared_format_is_refused() {
    let (d, _) = pile(
        &records_sql("*", ", format = 'json', exclude = 't.tdy.*'"),
        &[("a.txt", NDJSON), ("b.csv", "id,name\n9,z\n")],
    );
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok, "{out}");
    assert!(out.contains("a.txt") && out.contains("b.csv"), "{out}");
    assert!(!d.path().join("t.tdy.lock").exists(), "a pile with a refused member writes no lock");
}

/// The option speaks about members that are not workbooks, and the
/// `encoding` option says nothing about JSON.
#[test]
fn the_declaration_leaves_workbooks_alone_and_json_is_not_decoded_as_declared() {
    let t = Target::parse(&records_sql("*", ", format = 'json'")).unwrap();
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/umsatz.xlsx");
    let sample = tdy::sample::build(&book, 16 * 1024, Limits::default()).unwrap();
    let xl = tdy::sniff::sniff(&book, &sample, Limits::default()).unwrap().spec;
    let mismatches = tdy::conform::conforms(&xl, &t).err().unwrap_or_default();
    assert!(!mismatches.iter().any(|m| matches!(m, Mismatch::FileFormat { .. })), "{mismatches:?}");

    let utf8 = "{\"id\": 1, \"name\": \"Zürich\"}\n{\"id\": 2, \"name\": \"Genève\"}\n";
    let (d, _) = pile(&records_sql("*.txt", ", format = 'json', encoding = 'windows-1252'"), &[("m.txt", utf8)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT name FROM dataset('t.tdy.sql') ORDER BY id", "--format", "csv"]);
    assert!(ok && out.contains("Zürich") && out.contains("Genève"), "{out}");
}

/// The words a target may use, and the one it may use once.
#[test]
fn a_file_format_declaration_is_one_of_two_words() {
    assert_eq!(Target::parse(&records_sql("x", ", format = 'json'")).unwrap().format, Some(tdy::target::FileFormat::Json));
    assert_eq!(Target::parse(&records_sql("x", "")).unwrap().format, None);
    for (value, why) in [
        ("ndjson", "write format = 'json'"),
        ("csv", "'delimited'"),
        ("excel", "not a workbook"),
        ("JSON", "'delimited'"),
        ("", "'delimited'"),
    ] {
        let e = refused(&records_sql("x", &format!(", format = '{value}'")));
        assert!(e.contains(why), "{value}: {e}");
    }
    let e = refused(&records_sql("x", ", format = 'json', format = 'delimited'"));
    assert!(e.contains("`format` is set more than once"), "{e}");
}

/// Enforced, hashed, and seen when it changes: a plan that reads the file
/// as the other kind does not conform, and tdy's own plan made under a
/// declaration since retracted is made again, under both plan storages.
#[test]
fn a_changed_file_format_declaration_plans_the_member_again() {
    let json = Target::parse(&records_sql("*.txt", ", format = 'json'")).unwrap();
    let delimited = Target::parse(&records_sql("*.txt", ", format = 'delimited'")).unwrap();
    let none = Target::parse(&records_sql("*.txt", "")).unwrap();
    assert_ne!(tdy::lockfile::target_hash(&json), tdy::lockfile::target_hash(&none));
    assert_ne!(tdy::lockfile::target_hash(&json), tdy::lockfile::target_hash(&delimited));

    for plans in ["", ", plans = 'lock'"] {
        let (d, _) = pile(&records_sql("*.txt", &format!(", format = 'json'{plans}")), &[("m.txt", NDJSON)]);
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok, "{plans}: {out}");
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && out.contains("(existing spec)"), "{plans}: unchanged, the plan is reused: {out}");

        if plans.is_empty() {
            let spec = fit(&d.path().join("m.txt"), &json, Limits::default()).unwrap().spec;
            assert!(tdy::conform::conforms(&spec, &json).is_ok());
            let e = tdy::conform::conforms(&spec, &delimited).expect_err("JSON under 'delimited'");
            assert!(e.iter().any(|m| matches!(m, Mismatch::FileFormat { .. })), "{e:?}");
        }

        redeclare(d.path(), &records_sql("*.txt", plans));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok && out.contains("GAP") && !out.contains("(existing spec)"), "{plans}: retracted: {out}");

        redeclare(d.path(), &records_sql("*.txt", &format!(", format = 'delimited'{plans}")));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok && out.contains("GAP") && !out.contains("(existing spec)"), "{plans}: the other kind: {out}");
    }
}
