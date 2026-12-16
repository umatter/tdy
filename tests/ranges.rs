//! Where the tables are on a sheet, declared: `WITH (ranges = 'B3:D5, F3:H5')`.
//!
//! The split at blank rows parts tables that are stacked. It cannot part two
//! that share their rows, and it cannot tell a table of percentages under the
//! same header from more of the same. A person sees it, so the target says
//! it, and each range is a member of its own.
//!
//! What has to hold: nothing outside the ranges is read, nothing beside them
//! is lost without a word (a table grows; a range does not), and a member
//! reads its own range and no other.

use std::path::{Path, PathBuf};

use tdy::config::Limits;
use tdy::conform::{conforms, Mismatch};
use tdy::fit::{fit, FitError};
use tdy::spec::*;
use tdy::target::Target;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join("ranges")
}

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

fn sql(options: &str) -> String {
    format!(
        "CREATE TABLE offices (\n  region TEXT NOT NULL OPTIONS(matches = 'Region'),\n  \
         year BIGINT NOT NULL OPTIONS(from = 'header'),\n  \
         amount BIGINT NOT NULL OPTIONS(from = 'cells')\n) WITH ({options});\n"
    )
}

/// A scratch directory with copies of `files` and a target over them.
fn pile(options: &str, files: &[&str]) -> tempfile::TempDir {
    let d = tempfile::TempDir::new().unwrap();
    for f in files {
        std::fs::copy(corpus().join(f), d.path().join(f)).unwrap();
    }
    std::fs::write(d.path().join("t.tdy.sql"), sql(options)).unwrap();
    d
}

fn retarget(d: &tempfile::TempDir, options: &str) {
    std::fs::write(d.path().join("t.tdy.sql"), sql(options)).unwrap();
}

fn totals(dir: &Path, target: &str) -> String {
    let (ok, out) =
        tdy_in(dir, &["query", &format!("SELECT count(*) AS n, sum(amount) AS s FROM dataset('{target}')")]);
    assert!(ok, "{out}");
    out
}

fn refused(options: &str) -> String {
    match Target::parse(&sql(options)) {
        Ok(_) => panic!("accepted: {options}"),
        Err(e) => format!("{e:#}"),
    }
}

const TWO: &str = "files = '*.xlsx', ranges = 'B3:D5, F3:H5'";

#[test]
fn the_pile_is_its_declared_ranges_and_nothing_else() {
    let d = tempfile::TempDir::new().unwrap();
    for f in ["offices-2021.csv", "offices-2022.xlsx", "offices-2024.xlsx", "offices.tdy.sql"] {
        std::fs::copy(corpus().join(f), d.path().join(f)).unwrap();
    }
    let (ok, out) = tdy_in(d.path(), &["fit", "offices.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(out.contains("5 of 5 member(s) fit"), "{out}");
    // A declaration authorises the reading: nobody is asked.
    assert!(!out.contains("REVIEW"), "{out}");
    // The members stand in the order the files were matched in.
    let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("{s} is not in {out}"));
    let order =
        ["offices-2021.csv ", "offices-2022.xlsx#1", "offices-2022.xlsx#2", "offices-2024.xlsx#1", "offices-2024.xlsx#2"];
    assert!(order.windows(2).all(|w| at(w[0]) < at(w[1])), "{out}");
    assert!(out.contains("note: declared range F3:H5 of sheet \"Data\" is read"), "{out}");
    // What else is on the sheet is named, once per sheet.
    assert_eq!(out.matches("hold two or more cells and are not read: 8–10").count(), 2, "{out}");
    let q = totals(d.path(), "offices.tdy.sql");
    assert!(q.contains("| 20 | 282 |"), "{q}");

    // A second fit reuses the plans and says the same.
    let (ok, again) = tdy_in(d.path(), &["fit", "offices.tdy.sql"]);
    assert!(ok && again.contains("5 of 5 member(s) fit"), "{again}");
    assert_eq!(again.matches("declared range F3:H5 of sheet").count(), 2, "{again}");
    assert!(totals(d.path(), "offices.tdy.sql").contains("| 20 | 282 |"));
}

/// The same pile with its plans in the lock: one plan per range, and a
/// member's lock entry names its own.
#[test]
fn plans_in_the_lock_read_the_same() {
    let d = pile(&format!("{TWO}, plans = 'lock'"), &["offices-2022.xlsx", "offices-2024.xlsx"]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(!d.path().join("offices-2022.xlsx#1.tdy.toml").exists());
    assert!(totals(d.path(), "t.tdy.sql").contains("| 16 | 232 |"));
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("4 of 4 member(s) fit"), "{out}");
}

/// One range leaves the file a plain member, and fitting the file alone
/// reads it too.
#[test]
fn one_range_is_the_plain_file() {
    let d = pile("files = '*.xlsx', ranges = 'F3:H5'", &["offices-2022.xlsx"]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("1 of 1 file(s) fit"), "{out}");
    assert!(d.path().join("offices-2022.xlsx.tdy.toml").exists());
    assert!(totals(d.path(), "t.tdy.sql").contains("| 4 | 26 |"), "{}", totals(d.path(), "t.tdy.sql"));

    let t = Target::load(&d.path().join("t.tdy.sql")).unwrap();
    let fitted = fit(&d.path().join("offices-2022.xlsx"), &t, Limits::default()).unwrap();
    let Extraction::Excel { range, sheet_name, .. } = &fitted.spec.extraction else { panic!("not a workbook") };
    assert_eq!((range.as_deref(), sheet_name.as_deref()), (Some("F3:H5"), Some("Data")));
}

/// Several ranges are several members, and one file cannot be fitted as one.
#[test]
fn a_single_file_fit_of_several_ranges_names_the_pile() {
    let t = Target::parse(&sql(TWO)).unwrap();
    let e = fit(&corpus().join("offices-2022.xlsx"), &t, Limits::default()).unwrap_err();
    assert!(matches!(e, FitError::Declared(_)), "{e}");
    assert!(e.to_string().contains("offices-2022.xlsx#1"), "{e}");
}

/// The next edition is one row longer. The range still reads, and reads one
/// row too few: the row under it is named and a person is asked.
#[test]
fn a_table_that_has_outgrown_its_range_waits_on_a_person() {
    let d = pile(TWO, &["grown-2025.xlsx"]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let asked = "REVIEW: beside declared range B3:D5: row 6, directly below, holds 3 filled cell(s)";
    assert!(out.contains(asked), "{out}");
    assert!(out.contains("1 member(s) need a human"), "{out}");
    let (ok, q) = tdy_in(d.path(), &["query", "SELECT * FROM dataset('t.tdy.sql')"]);
    assert!(!ok && q.contains("grown-2025.xlsx#1"), "{q}");
    // The reused plan is asked the same, and an acceptance is kept.
    let (_, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(out.contains(asked), "{out}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql", "--accept", "grown-2025.xlsx#1"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW"), "{out}");

    // The range made longer is the other answer.
    retarget(&d, "files = '*.xlsx', ranges = 'B3:D6, F3:H5'");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW"), "{out}");
    assert!(totals(d.path(), "t.tdy.sql").contains("| 10 | 146 |"), "{}", totals(d.path(), "t.tdy.sql"));
}

/// A column cut off is a table cut off.
#[test]
fn a_range_that_leaves_out_a_column_asks() {
    let d = pile("files = '*.xlsx', ranges = 'B3:C5'", &["offices-2022.xlsx"]);
    let wide = "CREATE TABLE offices (region TEXT NOT NULL OPTIONS(matches = 'Region'), \
                y2021 BIGINT NOT NULL OPTIONS(matches = '2021')) WITH (files = '*.xlsx', ranges = 'B3:C5');";
    std::fs::write(d.path().join("t.tdy.sql"), wide).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(out.contains("column D, directly to the right, holds 3 filled cell(s)"), "{out}");
}

#[test]
fn a_workbook_that_cannot_hold_the_ranges_is_refused_by_name() {
    let d = pile(TWO, &["refused-empty.xlsx", "refused-two-sheets.xlsx"]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok, "{out}");
    assert!(out.contains("declares range F3:H5, and the sheet's cells are B1:D4: none are in it"), "{out}");
    assert!(out.contains("has 2 sheets: \"Data\", \"Notes\""), "{out}");
    assert!(!d.path().join("t.tdy.lock").exists());

    // Naming the sheet settles the second.
    let d = pile(&format!("{TWO}, sheet = 'Data'"), &["refused-two-sheets.xlsx"]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(totals(d.path(), "t.tdy.sql").contains("| 8 | 36 |"));
}

/// A range is cells read: its own spec, and the place it has in the list.
/// A spec holding another member's range is one table counted twice.
#[test]
fn conformance_holds_a_spec_to_its_own_range() {
    let t = Target::parse(&sql(TWO)).unwrap();
    let one = Target::parse(&sql("files = '*.xlsx', ranges = 'B3:D5'")).unwrap();
    let mut spec = fit(&corpus().join("offices-2022.xlsx"), &one, Limits::default()).unwrap().spec;
    let set = |spec: &mut ParseSpec, r: Option<&str>, o: Option<u32>| {
        let Extraction::Excel { range, region_ordinal, .. } = &mut spec.extraction else { panic!("not a workbook") };
        *range = r.map(String::from);
        *region_ordinal = o;
    };
    let off = |spec: &ParseSpec, t: &Target| match conforms(spec, t) {
        Ok(_) => false,
        Err(m) => m.iter().any(|m| matches!(m, Mismatch::Range { .. })),
    };
    for (r, o, t, wrong) in [
        (Some("B3:D5"), Some(1), &t, false),
        (Some("F3:H5"), Some(2), &t, false),
        // A person's sidecar may spell it as they like, and for one range
        // needs no ordinal.
        (Some("b3:d5"), None, &one, false),
        (Some("F3:H5"), Some(1), &t, true),
        (Some("B3:D5"), Some(3), &t, true),
        (Some("B3:D5"), Some(0), &t, true),
        (Some("B3:D5"), None, &t, true),
        (Some("B3:D6"), Some(1), &t, true),
        (None, None, &one, true),
    ] {
        set(&mut spec, r, o);
        assert_eq!(off(&spec, t), wrong, "{r:?} {o:?}");
    }
}

/// Changed, reordered or retracted, the declaration makes tdy's plans again.
#[test]
fn a_changed_declaration_plans_again() {
    let d = pile("files = '*.xlsx', ranges = 'B3:D5'", &["offices-2022.xlsx"]);
    assert!(tdy_in(d.path(), &["fit", "t.tdy.sql"]).0);
    assert!(totals(d.path(), "t.tdy.sql").contains("| 4 | 10 |"));

    retarget(&d, "files = '*.xlsx', ranges = 'F3:H5'");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT * FROM dataset('t.tdy.sql')"]);
    assert!(!ok, "the lock is about another declaration: {out}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(totals(d.path(), "t.tdy.sql").contains("| 4 | 26 |"), "{}", totals(d.path(), "t.tdy.sql"));

    // With no declaration the sheet is read as any sheet is — here refused,
    // since two columns are called `Region` — and never through the old plan.
    retarget(&d, "files = '*.xlsx'");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("2 columns of this file match"), "{out}");

    // Reordered, `#1` is the other table.
    let d = pile(TWO, &["offices-2022.xlsx"]);
    assert!(tdy_in(d.path(), &["fit", "t.tdy.sql"]).0);
    retarget(&d, "files = '*.xlsx', ranges = 'F3:H5, B3:D5'");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (_, q) = tdy_in(
        d.path(),
        &["query", "SELECT region, count(*) AS n FROM dataset('t.tdy.sql') GROUP BY region ORDER BY region"],
    );
    for r in ["Bern", "Genf", "Jura", "Vaud"] {
        assert!(q.contains(&format!("| {r}   | 2 |")), "{q}");
    }
}

#[test]
fn one_range_of_one_workbook_can_be_excluded() {
    let d = pile(&format!("{TWO}, exclude = 'offices-2022.xlsx#2'"), &["offices-2022.xlsx"]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(totals(d.path(), "t.tdy.sql").contains("| 4 | 10 |"));
}

#[test]
fn profile_reads_a_range() {
    let p = corpus().join("offices-2022.xlsx");
    let p = p.to_str().unwrap();
    let (ok, out) = tdy_in(&corpus(), &["profile", p, "--range", "f3:h5"]);
    assert!(ok, "{out}");
    assert!(out.contains("F3:H5") && out.contains("Genf") && !out.contains("Bern"), "{out}");
    let (ok, out) = tdy_in(&corpus(), &["profile", p, "--range", "F3:H5", "--rows", "3-5"]);
    assert!(!ok && out.contains("give one"), "{out}");
}

/// `header_rows` under a range is its first rows, with nothing searched for.
#[test]
fn a_declared_header_height_is_the_top_of_the_range() {
    let h = "files = '*.xlsx', header_rows = '2', ranges = ";
    assert!(refused(&format!("{h}'B3:D4'")).contains("makes all of them header"));
    let t = Target::parse(
        "CREATE TABLE o (region TEXT OPTIONS(matches = 'col_1'), \
         office TEXT OPTIONS(matches = 'Region Bern')) \
         WITH (files = '*.xlsx', header_rows = '2', ranges = 'A3:B5');",
    )
    .unwrap();
    let fitted = fit(&corpus().join("offices-2022.xlsx"), &t, Limits::default()).unwrap();
    assert!(
        matches!(fitted.spec.transforms.first(), Some(Transform::PromoteHeader { rows: 2, .. })),
        "{:?}",
        fitted.spec.transforms
    );
}

#[test]
fn the_target_refuses_ranges_it_cannot_mean() {
    for (text, why) in [
        ("''", "names no cells"),
        ("'B3'", "range must look like"),
        ("'D5:B3'", "runs backwards"),
        ("'B3:D3'", "is one row"),
        ("'B0:D3'", "rows start at 1"),
        ("'A1:XFE9'", "past the last cell"),
        ("'A1:B1048577'", "past the last cell"),
        ("'B3:D5, D5:F9'", "share cells"),
        ("'B3:D5, B3:D5'", "share cells"),
    ] {
        let e = refused(&format!("files = '*.xlsx', ranges = {text}"));
        assert!(e.contains(why), "{text}: {e}");
    }
    assert!(refused("files = '*.xlsx', ranges = 'B3:D5', ranges = 'F3:H5'").contains("more than once"));
    let t = Target::parse(&sql("files = '*.xlsx', ranges = ' b3:d5 ,f3:h5'")).unwrap();
    assert_eq!(t.ranges, ["B3:D5", "F3:H5"]);
}

/// The last rows of a table, taken for its header, have no record under them
/// and so nothing to fail on. Found on a sheet whose label column is bound
/// by position: rows of figures were read as a header over an empty table.
#[test]
fn a_header_with_no_record_under_it_does_not_stand_for_one_that_fails() {
    let d = tempfile::TempDir::new().unwrap();
    std::fs::write(
        d.path().join("a.csv"),
        "Report;;;\n;2021;;2022\nx;Q1;Q2;Q1\nBern;1;2;n.k.\nVaud;2021;2022;2023\nUri;4;5;6\n",
    )
    .unwrap();
    let sql = "CREATE TABLE t (region TEXT NOT NULL OPTIONS(matches = 'x, Vaud Uri'), \
               year BIGINT NOT NULL OPTIONS(from = 'header', row = '1'), \
               quarter TEXT NOT NULL OPTIONS(from = 'header', row = '2'), \
               amount BIGINT NOT NULL OPTIONS(from = 'cells')) WITH (files = '*.csv', header_rows = '2');";
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("n.k."), "{out}");

    // A file that is a header and nothing else is still that header.
    std::fs::write(d.path().join("a.csv"), ";2021;;2022\nx;Q1;Q2;Q1\n").unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, q) = tdy_in(d.path(), &["query", "SELECT count(*) AS n FROM dataset('t.tdy.sql')"]);
    assert!(ok && q.contains("| 0 |"), "{q}");
}
