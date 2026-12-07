//! A target that is long where the file is wide: the declared wide reading.
//!
//! The corpus is `testdata/wide_exports/` (generator 21): four exports that
//! must join — three with one column per year, one already long — and four
//! that must be refused. The target declares the reading with `from =
//! 'header'` on the key and `from = 'cells'` on the value; `tdy fit` plans an
//! `unpivot` for the members that need one.
//!
//! As in `tests/fit.rs`, the total is asserted and not only the shape: a
//! planner that also unpivoted the `Total` column would conform, execute and
//! report 865.75.

use std::path::{Path, PathBuf};

use tdy::config::Limits;
use tdy::conform::conforms;
use tdy::fit::{fit, review_reasons_for, FitError, Gap};
use tdy::spec::Transform;
use tdy::target::Target;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join("wide_exports")
}

fn target() -> Target {
    Target::load(&corpus().join("umsatz.tdy.sql")).expect("the corpus target must parse")
}

fn tdy_cli(args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tdy")).args(args).output().expect("run tdy");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

/// One file and one target in a scratch directory.
fn pair(csv: &str, sql: &str) -> (tempfile::TempDir, PathBuf, Target) {
    let d = tempfile::TempDir::new().unwrap();
    let f = d.path().join("m.csv");
    std::fs::write(&f, csv).unwrap();
    let t = Target::parse(sql).unwrap_or_else(|e| panic!("target must parse: {e:#}"));
    (d, f, t)
}

fn unpivot_of(spec: &tdy::spec::ParseSpec) -> Option<(Vec<String>, Vec<String>)> {
    spec.transforms.iter().find_map(|t| match t {
        Transform::Unpivot { id_columns, value_columns, .. } => {
            Some((id_columns.clone(), value_columns.clone()))
        }
        _ => None,
    })
}

fn gaps_of(e: FitError) -> Vec<Gap> {
    match e {
        FitError::Gaps(g) => g,
        other => panic!("expected gaps, got: {other}"),
    }
}

const WIDE: &str = "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
     jahr BIGINT NOT NULL OPTIONS(from = 'header'), \
     umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv')";

/// Each wide member gets an unpivot over exactly its year columns, carrying
/// the canton through; the long member binds by name and gets none.
#[test]
fn wide_members_are_unpivoted_and_the_long_one_is_not() {
    let t = target();
    let expect: &[(&str, Option<&[&str]>)] = &[
        ("umsatz-a.csv", Some(&["2021", "2022", "2023"])),
        ("umsatz-b.csv", None),
        ("umsatz-c.csv", Some(&["2021", "2022"])),
        ("umsatz-d.csv", Some(&["2024", "2025"])),
    ];
    for (name, years) in expect {
        let fitted = fit(&corpus().join(name), &t, Limits::default())
            .unwrap_or_else(|e| panic!("{name} should fit but did not:\n{e}"));
        assert!(conforms(&fitted.spec, &t).is_ok(), "{name}: does not conform");
        // The declaration is the authorisation: nothing waits on a person.
        assert!(fitted.review.is_none(), "{name}: {:?}", fitted.review);
        match (years, unpivot_of(&fitted.spec)) {
            (Some(want), Some((ids, values))) => {
                assert_eq!(ids, ["Kanton"], "{name}");
                assert_eq!(&values, want, "{name}");
            }
            (None, None) => {}
            (want, got) => panic!("{name}: expected unpivot over {want:?}, planned {got:?}"),
        }
    }
}

/// The whole pile as one relation, through the binary: the ground truth the
/// generator states. A blank cell is a row with a NULL, never a missing row.
#[test]
fn the_pile_has_the_right_rows_and_total() {
    let d = tempfile::TempDir::new().unwrap();
    for e in std::fs::read_dir(corpus()).unwrap().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with("umsatz") && !n.ends_with(".tdy.toml") && !n.ends_with(".tdy.lock") {
            std::fs::copy(e.path(), d.path().join(&n)).unwrap();
        }
    }
    let t = d.path().join("umsatz.tdy.sql");
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap()]);
    assert!(ok, "{text}");
    assert!(text.contains("4 of 4 file(s) fit"), "{text}");
    // The columns nothing reads are said under the member, not only in its sidecar.
    assert!(
        text.contains("note: not unpivoted, and in no declared column: \"Total\", \"Bemerkung\""),
        "{text}"
    );
    // A binding names what the file has, not the transform's own output.
    assert!(text.contains("jahr<-the header of 3 columns"), "{text}");

    let sql = format!(
        "SELECT count(*) AS n, count(umsatz) AS v, sum(umsatz) AS s, min(jahr) AS lo, max(jahr) AS hi \
         FROM dataset('{}')",
        t.display()
    );
    let (ok, out) = tdy_cli(&["query", &sql, "--format", "csv"]);
    assert!(ok, "{out}");
    assert!(out.contains("19,16,835.75,2021,2025"), "{out}");

    // The same answer frozen: the plan in the sidecar is the whole of it.
    let (ok, frozen) = tdy_cli(&["query", &sql, "--format", "csv", "--frozen"]);
    assert!(ok, "{frozen}");
    assert!(frozen.contains("19,16,835.75,2021,2025"), "{frozen}");
}

/// Four ways for an unpivot to be quietly wrong, each refused with the fact
/// that refuses it.
#[test]
fn the_members_that_must_not_join_are_refused() {
    let t = target();
    let expect: &[(&str, &[&str])] = &[
        (
            "refused-two-measures.csv",
            &["0 of the file's unclaimed header cell(s) read as BIGINT", "\"Kosten 2021\""],
        ),
        (
            "refused-duplicate-year.csv",
            &["the header cells \"2021\" and \"2021\" are the same `jahr`"],
        ),
        // The gap names the column the cell is under, and the row.
        ("refused-text-cell.csv", &["reads \"2022\"", "row 2", "siehe Bericht"]),
        ("refused-one-year.csv", &["1 of the file's unclaimed header cell(s) read as BIGINT"]),
    ];
    for (name, wants) in expect {
        let text = match fit(&corpus().join(name), &t, Limits::default()) {
            Ok(f) => panic!("{name} must be refused, but was planned: {:?}", f.spec.transforms),
            Err(e) => e.to_string(),
        };
        for w in *wants {
            assert!(text.contains(w), "{name}: expected {w:?} in:\n{text}");
        }
    }
}

/// Undeclared, the planner never unpivots: the same file under a target with
/// no `from` is a gap — one that names the declaration, as a `%y` column
/// names `year_pivot`.
#[test]
fn an_undeclared_wide_file_is_a_gap_that_names_the_declaration() {
    let (_d, f, t) = pair(
        "Kanton;2021;2022;2023\nZH;100.00;120.00;140.50\n",
        "CREATE TABLE u (kanton TEXT NOT NULL, jahr BIGINT NOT NULL, umsatz DECIMAL(12,2)) \
         WITH (files = '*.csv')",
    );
    let gaps = gaps_of(fit(&f, &t, Limits::default()).expect_err("no declaration, no unpivot"));
    let jahr = gaps.iter().find(|g| g.column() == "jahr").expect("a gap for jahr");
    match jahr {
        Gap::NoCandidate { wide, .. } => {
            assert_eq!(wide.as_deref().map(|w| w.as_slice()), Some(&["2021".to_string(), "2022".into(), "2023".into()][..]))
        }
        other => panic!("{other:?}"),
    }
    let text = jahr.message();
    assert!(text.contains("3 header cell(s) read as BIGINT"), "{text}");
    assert!(text.contains("jahr BIGINT OPTIONS(from = 'header')"), "{text}");

    // An ordinary missing column gets no such hint: one numeric header is
    // not a wide table, and a text column's "every header reads as text" is
    // not evidence of anything.
    let (_d, f, t) = pair(
        "Kanton;2021;Name\nZH;1;x\n",
        "CREATE TABLE u (kanton TEXT NOT NULL, jahr BIGINT NOT NULL, ort TEXT NOT NULL) \
         WITH (files = '*.csv')",
    );
    for g in gaps_of(fit(&f, &t, Limits::default()).expect_err("two columns are missing")) {
        match g {
            Gap::NoCandidate { wide, .. } => assert!(wide.is_none(), "{wide:?}"),
            other => panic!("{other:?}"),
        }
    }
}

/// An unpivot is a judgement — the value column's name is nowhere in the
/// file — so a spec carrying one waits on a person unless the target
/// declares that very reading. The spec is the planner's own; only the
/// target it is held against changes.
#[test]
fn an_unpivot_waits_on_a_person_unless_the_target_declares_it() {
    let (_d, f, declared) = pair("Kanton;2021;2022\nZH;100.00;120.00\n", WIDE);
    let spec = fit(&f, &declared, Limits::default()).unwrap().spec;
    assert!(review_reasons_for(&spec, &declared).is_empty());

    let undeclared = Target::parse(
        "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), jahr BIGINT NOT NULL, \
         umsatz DECIMAL(12,2)) WITH (files = '*.csv')",
    )
    .unwrap();
    assert!(conforms(&spec, &undeclared).is_ok(), "the same schema either way");
    let reasons = review_reasons_for(&spec, &undeclared);
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].starts_with("`umsatz` is read from the cells under 2 column(s) unpivoted into `jahr`"),
        "{reasons:?}"
    );

    // Declared the other way round — the header is the revenue, the cells
    // the years — is not this spec's reading, and does not authorise it.
    let swapped = Target::parse(
        "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
         jahr BIGINT NOT NULL OPTIONS(from = 'cells'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'header')) WITH (files = '*.csv')",
    )
    .unwrap();
    assert_eq!(review_reasons_for(&spec, &swapped).len(), 1);
}

/// A blank under a NOT NULL value column is refused naming where it is;
/// under a nullable one it is a row (asserted by the pile's count above).
#[test]
fn a_blank_cell_under_a_not_null_value_is_refused() {
    let (_d, f, t) = pair(
        "Kanton;2021;2022\nZH;100.00;120.00\nTI;30.00;\n",
        &WIDE.replace("umsatz DECIMAL(12,2)", "umsatz DECIMAL(12,2) NOT NULL"),
    );
    let text = fit(&f, &t, Limits::default()).expect_err("a null in a NOT NULL column").to_string();
    assert!(text.contains("`umsatz`"), "{text}");
    assert!(text.contains("\"2022\""), "the gap must name the column the blank is under:\n{text}");
}

/// Two header cells that are one key under the format that reads them are
/// duplicates even when spelt differently.
#[test]
fn two_spellings_of_one_date_are_one_key() {
    let (_d, f, t) = pair(
        "Kanton;01.02.2021;1.2.2021;01.03.2021\nZH;1.00;2.00;3.00\n",
        "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
         monat DATE NOT NULL OPTIONS(from = 'header'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv', date_order = 'dmy')",
    );
    let text = fit(&f, &t, Limits::default()).expect_err("one day twice").to_string();
    assert!(text.contains("are the same `monat` (2021-02-01)"), "{text}");
}

/// `keys` lists the header cells that are keys: exactly those are unpivoted,
/// so `Total` and `2023` stay out. `matches` keeps its meaning on the key
/// column — another name for the column in a member that is already long.
#[test]
fn keys_lists_the_header_cells_that_are_keys() {
    let (_d, f, t) = pair(
        "Kanton;Q1;Q2;Q3;Q4;Total\nZH;1.00;2.00;3.00;4.00;10.00\n",
        "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
         quartal TEXT NOT NULL OPTIONS(from = 'header', keys = 'Q1, Q2, Q3, Q4'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv')",
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let (_, values) = unpivot_of(&fitted.spec).expect("an unpivot");
    assert_eq!(values, ["Q1", "Q2", "Q3", "Q4"]);
    assert!(
        fitted.notes.iter().any(|n| n.contains("\"Total\"") && n.contains("`keys` does not list them")),
        "{:?}",
        fitted.notes
    );

    let (_d, f, t) = pair(
        "Kanton;2021;2022;2023\nZH;1.00;2.00;3.00\n",
        &WIDE.replace("from = 'header'", "from = 'header', keys = '2021, 2022', matches = 'Year'"),
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let (_, values) = unpivot_of(&fitted.spec).expect("an unpivot");
    assert_eq!(values, ["2021", "2022"]);

    // The same target over a long member that calls the key `Year`.
    let (_d, f, _) = pair("Kanton;Year;umsatz\nZH;2021;1.00\n", WIDE);
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(unpivot_of(&fitted.spec).is_none());
    assert_eq!(fitted.spec.columns[1].source.as_deref(), Some("Year"));
}

/// What a target may say about a wide reading, and what it may not.
#[test]
fn the_target_refuses_a_half_declared_wide_reading() {
    let table = |cols: &str| format!("CREATE TABLE u (k TEXT, {cols}) WITH (files = '*.csv')");
    let refused: &[(&str, &str)] = &[
        // One half without the other.
        ("j BIGINT OPTIONS(from = 'header'), v BIGINT", "exactly one of each"),
        ("j BIGINT, v BIGINT OPTIONS(from = 'cells')", "exactly one of each"),
        // Two keys.
        (
            "j BIGINT OPTIONS(from = 'header'), q BIGINT OPTIONS(from = 'header'), \
             v BIGINT OPTIONS(from = 'cells')",
            "exactly one of each",
        ),
        ("j BIGINT OPTIONS(from = 'top'), v BIGINT OPTIONS(from = 'cells')", "from = \"top\" is not supported"),
        (
            "j BIGINT OPTIONS(from = 'header', from = 'header'), v BIGINT OPTIONS(from = 'cells')",
            "from is set more than once",
        ),
        // A second answer to where the value comes from.
        (
            "j BIGINT OPTIONS(from = 'header'), v BIGINT OPTIONS(from = 'cells', if_missing = 'null')",
            "from and if_missing cannot be declared together",
        ),
        // A text key takes every header cell unless it lists its keys.
        (
            "j TEXT OPTIONS(from = 'header'), v BIGINT OPTIONS(from = 'cells')",
            "from = 'header' on a TEXT column needs keys",
        ),
        // A list of keys on a column that reads no header.
        ("j BIGINT OPTIONS(keys = '1, 2'), v BIGINT", "keys lists the header cells"),
    ];
    for (cols, want) in refused {
        let e = match Target::parse(&table(cols)) {
            Ok(_) => panic!("{cols} must be refused"),
            Err(e) => format!("{e:#}"),
        };
        assert!(e.contains(want), "{cols}: expected {want:?} in:\n{e}");
    }
    assert!(Target::parse(&table("j BIGINT OPTIONS(from = 'header'), v BIGINT OPTIONS(from = 'cells')")).is_ok());
}

/// Declaring or retracting the reading changes which members can be planned
/// and what their cells mean, so it voids the proofs; a target that declares
/// none hashes as it always did (pinned in `lockfile`'s own tests).
#[test]
fn the_declaration_is_part_of_the_target_hash() {
    let plain = Target::parse(
        "CREATE TABLE u (k TEXT, j BIGINT, v BIGINT) WITH (files = '*.csv')",
    )
    .unwrap();
    let wide = Target::parse(
        "CREATE TABLE u (k TEXT, j BIGINT OPTIONS(from = 'header'), v BIGINT OPTIONS(from = 'cells')) \
         WITH (files = '*.csv')",
    )
    .unwrap();
    let swapped = Target::parse(
        "CREATE TABLE u (k TEXT, j BIGINT OPTIONS(from = 'cells'), v BIGINT OPTIONS(from = 'header')) \
         WITH (files = '*.csv')",
    )
    .unwrap();
    let h = tdy::lockfile::target_hash;
    assert_ne!(h(&plain), h(&wide));
    assert_ne!(h(&wide), h(&swapped));
}

/// A hand-written unpivot sidecar in a pile whose target does not declare
/// the reading is refused by `dataset()` until a person accepts it.
#[test]
fn a_hand_written_unpivot_in_a_pile_needs_accepting() {
    let d = tempfile::TempDir::new().unwrap();
    let f = d.path().join("m.csv");
    std::fs::write(&f, "Kanton;2021;2022\nZH;100.00;120.00\n").unwrap();
    let declared = d.path().join("u.tdy.sql");
    std::fs::write(&declared, WIDE).unwrap();
    let (ok, text) = tdy_cli(&["fit", declared.to_str().unwrap()]);
    assert!(ok, "{text}");
    assert!(!text.contains("REVIEW"), "{text}");

    // The same sidecar, now a person's, under a target that says nothing.
    let sc = d.path().join("m.csv.tdy.toml");
    let planned = std::fs::read_to_string(&sc).unwrap();
    std::fs::write(&sc, planned.replace("method = \"heuristic\"", "method = \"manual\"")).unwrap();
    std::fs::write(
        &declared,
        WIDE.replace(" OPTIONS(from = 'header')", "").replace(" OPTIONS(from = 'cells')", ""),
    )
    .unwrap();
    let (ok, text) = tdy_cli(&["fit", declared.to_str().unwrap()]);
    assert!(text.contains("REVIEW"), "ok={ok}\n{text}");
    assert!(text.contains("unpivoted into `jahr`"), "{text}");
    let sql = format!("SELECT sum(umsatz) FROM dataset('{}')", declared.display());
    let (ok, text) = tdy_cli(&["query", &sql]);
    assert!(!ok, "an unaccepted unpivot was served: {text}");

    let (ok, text) = tdy_cli(&["fit", declared.to_str().unwrap(), "--accept", "m.csv"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_cli(&["query", &sql]);
    assert!(ok && text.contains("220.00"), "{text}");
}

/// A header of dates over numbers is a row the sniffer reads as data, so no
/// header is promoted and nothing binds. Under a declared wide reading the
/// first row is tried as the header, and stands because `Kanton` binds there.
#[test]
fn a_header_of_dates_is_found_through_the_declaration() {
    let (_d, f, t) = pair(
        "Kanton;01.02.2021;01.03.2021;01.04.2021\nZH;1.00;2.00;3.00\nBE;4.00;5.00;6.00\nTI;7.00;8.00;9.00\n",
        "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
         monat DATE NOT NULL OPTIONS(from = 'header'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv', date_order = 'dmy')",
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let (ids, values) = unpivot_of(&fitted.spec).expect("an unpivot");
    assert_eq!(ids, ["Kanton"]);
    assert_eq!(values, ["01.02.2021", "01.03.2021", "01.04.2021"]);
    assert!(
        fitted.notes.iter().any(|n| n.starts_with("the first row is read as the header")),
        "{:?}",
        fitted.notes
    );
    // And the plan executes to the file's own numbers.
    let tp = f.with_file_name("u.tdy.sql");
    std::fs::write(&tp, &t.sql).unwrap();
    let (ok, out) = tdy_cli(&["fit", tp.to_str().unwrap()]);
    assert!(ok, "{out}");
    let sql = format!("SELECT count(*), sum(umsatz), min(monat) FROM dataset('{}')", tp.display());
    let (ok, out) = tdy_cli(&["query", &sql, "--format", "csv"]);
    assert!(ok && out.contains("9,45.00,2021-02-01"), "{out}");
}

// ── From the review of the first cut: each of these was a wrong reading ──

/// A headerless *long* file under a wide target: promoting its first row
/// satisfies the wide pair by itself (the row's cells become the keys), and
/// with every other column null-filled nothing bound by name. Served, the
/// first data row was the keys and the years were amounts.
#[test]
fn a_headerless_long_file_is_not_read_wide() {
    let (_d, f, t) = pair(
        "2021;100\n2022;200\n2023;300\n2024;400\n",
        "CREATE TABLE u (kanton TEXT OPTIONS(matches = 'Kanton', if_missing = 'null'), \
         jahr BIGINT NOT NULL OPTIONS(from = 'header'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv')",
    );
    let e = fit(&f, &t, Limits::default()).expect_err("must not fit");
    assert!(matches!(e, FitError::Gaps(_)), "{e}");
}

/// The gap report of a headerless long member is the file as the sniffer
/// framed it, not its first data row offered as a header.
#[test]
fn a_headerless_long_members_gaps_are_not_its_first_row() {
    let (_d, f, t) = pair("ZH;2021;100\nBE;2022;200\nTI;2023;300\n", WIDE);
    let gaps = gaps_of(fit(&f, &t, Limits::default()).expect_err("must not fit"));
    for g in &gaps {
        if let Gap::NoCandidate { header, .. } = g {
            assert!(!header.iter().any(|h| h == "ZH"), "{header:?}");
        }
    }
    assert!(gaps.len() >= 2, "{gaps:?}");
}

/// A date that is ambiguous alone (`01/02/2021`) is settled by the keys typed
/// together, as a column's values are; alone it was left out, and every day
/// up to the 12th went with it.
#[test]
fn a_date_key_ambiguous_alone_is_settled_by_the_others() {
    let sql = "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
         tag DATE NOT NULL OPTIONS(from = 'header'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv')";
    let (_d, f, t) = pair(
        "Kanton;01/02/2021;15/02/2021;28/02/2021\nZH;1;2;3\nBE;4;5;6\nTI;7;8;9\n",
        sql,
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let (_, values) = unpivot_of(&fitted.spec).expect("an unpivot");
    assert_eq!(values.len(), 3, "{values:?}");

    // All ambiguous: refused as an ambiguity, not as "the member is not wide".
    let (_d, f, t) = pair("Kanton;01/02/2021;03/02/2021\nZH;1;2\nBE;4;5\n", sql);
    let gaps = gaps_of(fit(&f, &t, Limits::default()).expect_err("must not fit"));
    assert!(gaps.iter().any(|g| matches!(g, Gap::AmbiguousFormat { .. })), "{gaps:?}");
}

/// A listed key is a value and is matched as written: `q1` is not `Q1`. It
/// used to be unpivoted as a third key the declaration never listed.
#[test]
fn a_listed_key_is_matched_as_written() {
    let (_d, f, t) = pair(
        "Region;Q1;Q2;q1;Total\nNord;1;2;3;6\nSued;4;5;6;15\n",
        "CREATE TABLE u (region TEXT NOT NULL, \
         quartal TEXT NOT NULL OPTIONS(from = 'header', keys = 'Q1, Q2'), \
         umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = '*.csv')",
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let (_, values) = unpivot_of(&fitted.spec).expect("an unpivot");
    assert_eq!(values, ["Q1", "Q2"]);
    assert!(fitted.notes.iter().any(|n| n.contains("\"q1\"") && n.contains("not unpivoted")), "{:?}", fitted.notes);
}

/// A declaration edited after the member was planned takes effect: narrowing
/// `keys` used to leave the old sidecar in force, summing a column the target
/// no longer lists. A person's sidecar that unpivots too much contradicts.
#[test]
fn an_edited_keys_list_replans_the_member() {
    let d = tempfile::TempDir::new().unwrap();
    std::fs::write(d.path().join("m.csv"), "Kanton;2021;2022;2030\nZH;100;200;1000\nBE;35;50;998\n").unwrap();
    let t = d.path().join("u.tdy.sql");
    let sql = |keys: &str| {
        format!(
            "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
             jahr BIGINT NOT NULL OPTIONS(from = 'header'{keys}), \
             umsatz DECIMAL(12,2) OPTIONS(from = 'cells')) WITH (files = 'm.csv')"
        )
    };
    let sum = || {
        let q = format!("SELECT sum(umsatz) AS s FROM dataset('{}')", t.display());
        tdy_cli(&["query", &q, "--frozen"])
    };
    std::fs::write(&t, sql("")).unwrap();
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap()]);
    assert!(ok && text.contains("the header of 3 columns"), "{text}");
    assert!(sum().1.contains("2383.00"), "{}", sum().1);

    std::fs::write(&t, sql(", keys = '2021, 2022'")).unwrap();
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap()]);
    assert!(ok && text.contains("the header of 2 columns"), "{text}");
    assert!(sum().1.contains("385.00"), "{}", sum().1);

    // Widened again: the sidecar that reads two columns conforms, and only a
    // plan sees that the file has the third.
    std::fs::write(&t, sql(", keys = '2021, 2022, 2030'")).unwrap();
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap()]);
    assert!(ok && text.contains("the header of 3 columns"), "{text}");

    // A person's sidecar unpivoting a column the declaration does not list.
    let side = d.path().join("m.csv.tdy.toml");
    let manual = std::fs::read_to_string(&side).unwrap().replace("method = \"heuristic\"", "method = \"manual\"");
    assert!(manual.contains("method = \"manual\""), "{manual}");
    std::fs::write(&side, manual).unwrap();
    std::fs::write(&t, sql(", keys = '2021, 2022'")).unwrap();
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap()]);
    assert!(!ok && text.contains("CONTRADICTS") && text.contains("2030"), "{text}");
}

/// One file has one header: the hint names the declaration once, on the
/// column whose type is a key's, not on the measure (`2021` is a DECIMAL too).
#[test]
fn the_wide_hint_goes_on_the_key_column_only() {
    let (_d, f, t) = pair(
        "Kanton;2021;2022;Total\nZH;1;2;3\nBE;4;5;9\n",
        "CREATE TABLE u (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
         amount DECIMAL(12,2), year BIGINT NOT NULL) WITH (files = '*.csv')",
    );
    let gaps = gaps_of(fit(&f, &t, Limits::default()).expect_err("must not fit"));
    let hinted: Vec<&str> = gaps
        .iter()
        .filter(|g| matches!(g, Gap::NoCandidate { wide: Some(_), .. }))
        .map(|g| g.column())
        .collect();
    assert_eq!(hinted, ["year"]);
}

/// `keys = '2021'` and `matches = 'k2021'` are different declarations.
#[test]
fn a_key_does_not_hash_like_a_match() {
    let t = |opt: &str| {
        Target::parse(&format!(
            "CREATE TABLE u (k TEXT, jahr BIGINT OPTIONS(from = 'header', {opt}), \
             v DOUBLE OPTIONS(from = 'cells')) WITH (files = '*.csv')"
        ))
        .unwrap()
    };
    assert_ne!(
        tdy::lockfile::target_hash(&t("keys = '2021'")),
        tdy::lockfile::target_hash(&t("matches = 'k2021'"))
    );
}

// ── A header of values under a title block (the corpus's workbooks, §9.1) ──

const BEER: &str = "CREATE TABLE beer (state TEXT NOT NULL OPTIONS(matches = 'State'), \
     year BIGINT NOT NULL OPTIONS(from = 'header'), \
     barrels DOUBLE OPTIONS(from = 'cells')) WITH (files = '*.csv')";

/// Title lines directly above the header, one cell each: read with no
/// question asked, whichever of the sniffer and the search finds the header.
#[test]
fn a_header_of_years_under_title_lines_is_found() {
    let (_d, f, t) = pair(
        "Brewery report\nIn barrels\nState;2008;2009;2010\nAK;15;25;35\nAL;4;5;6\nAR;7;8;9\nAZ;1;1;1\n",
        BEER,
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let (ids, values) = unpivot_of(&fitted.spec).expect("an unpivot");
    assert_eq!(ids, ["State"]);
    assert_eq!(values, ["2008", "2009", "2010"]);
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
}

/// Rows above the found header that are shaped like data are not read, and
/// that is a person's ruling: the member waits.
#[test]
fn data_shaped_rows_above_a_found_header_wait_on_a_person() {
    let (_d, f, t) = pair(
        "Region;West;x;y\nNote;see below;y;z\nState;2008;2009;2010\nAK;15;25;35\nAL;4;5;6\nAR;7;8;9\nAZ;1;1;1\n",
        BEER,
    );
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let review = fitted.review.expect("must wait on a person");
    assert!(review.contains("2 of the 2 row(s) above the header on row 3"), "{review}");
    assert!(fitted.notes.iter().any(|n| n.starts_with("row 3 is read as the header")), "{:?}", fitted.notes);
}

/// Two rows that each read as the header are two answers; neither is chosen.
#[test]
fn two_rows_that_read_as_the_header_are_refused() {
    let (_d, f, t) = pair(
        "State;2008;2009;2010\nState;2011;2012;2013\nAK;1.5;2.5;3.5\nAL;4;5;6\nAR;7;8;9\n",
        BEER,
    );
    let gaps = gaps_of(fit(&f, &t, Limits::default()).expect_err("must not fit"));
    assert!(
        gaps.iter().any(|g| matches!(g, Gap::Wide { why, .. } if why.contains("rows 1 and 2"))),
        "{gaps:?}"
    );
}

/// The official-statistics layout whole: titles, the header cut off by a
/// blank line, the body, a total line, a footnote. The split adopts the
/// header for the body; the total is not summed in, and is asked about.
#[test]
fn a_cut_off_header_of_years_is_adopted_by_its_block() {
    let d = tempfile::TempDir::new().unwrap();
    std::fs::write(
        d.path().join("a.csv"),
        "Brewery report\nIn barrels\n\nState;2008;2009;2010\n\nAK;1.5;2.5;3.5\nAL;4;5;6\nAR;7;8;9\nAZ;1;1;1\n\n\
         total;13.5;16.5;19.5\n\n* Data compiled from Line 15\n",
    )
    .unwrap();
    let t = d.path().join("beer.tdy.sql");
    std::fs::write(&t, BEER.replace("'*.csv'", "'a.csv'")).unwrap();
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap()]);
    assert!(ok, "{text}");
    assert!(text.contains("REVIEW") && text.contains("lines 11–11 was not read"), "{text}");
    let (ok, text) = tdy_cli(&["fit", t.to_str().unwrap(), "--accept", "a.csv"]);
    assert!(ok, "{text}");
    let q = format!("SELECT count(*) AS n, sum(barrels) AS s FROM dataset('{}')", t.display());
    let (ok, text) = tdy_cli(&["query", &q]);
    assert!(ok && text.contains("| 12 ") && text.contains("49.5"), "{text}");
}

/// Undeclared, no row is searched for: the frame is the sniffer's.
#[test]
fn no_header_is_searched_for_without_the_declaration() {
    let (_d, f, t) = pair(
        "Brewery report\nIn barrels\nState;2008;2009;2010\nAK;1.5;2.5;3.5\nAL;4;5;6\nAR;7;8;9\nAZ;1;1;1\n",
        "CREATE TABLE beer (state TEXT NOT NULL OPTIONS(matches = 'State'), \
         year BIGINT NOT NULL, barrels DOUBLE) WITH (files = '*.csv')",
    );
    assert!(fit(&f, &t, Limits::default()).is_err());
}
