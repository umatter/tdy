//! A column the files do not hold: `OPTIONS(from = 'file_name')`.
//!
//! The period a monthly export covers is very often only in its name, and
//! the paired-files study needed `_member` and string surgery in SQL, or a
//! hand-written sidecar per file, five times for it. A target column may be
//! declared as the member's `file_name`, its `file_stem` or its `sheet`,
//! with a `pattern` naming the part that is the value. The planner writes
//! the `source_name` transform a sidecar could always hold, checks the value
//! against the declared type before a row is read, and asks nothing: the
//! value is read off the member's own name, as declared.

use std::path::Path;

use tdy::config::Limits;
use tdy::conform::Mismatch;
use tdy::fit::{fit, FitError};
use tdy::spec::{SourcePart, Transform};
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

fn sales_sql(year: &str, with: &str) -> String {
    format!(
        "CREATE TABLE t ({year}region TEXT NOT NULL, amount DECIMAL(10,2) NOT NULL) \
         WITH (files = '*.csv'{with});"
    )
}

const YEAR: &str = r"year BIGINT NOT NULL OPTIONS(from = 'file_stem', pattern = '(\d{4})$'), ";
const Y23: &str = "region;amount\nBern;10.50\nZug;4.00\n";
const Y24: &str = "region;amount\nBern;11.00\nUri;2.25\n";

fn gaps(e: FitError) -> String {
    match e {
        FitError::Gaps(g) => format!("{g:?}"),
        other => panic!("not a gap report: {other:?}"),
    }
}

/// Two exports that differ only in their names become one table with the
/// year in it, typed as declared, with a note and nothing to accept.
#[test]
fn a_column_is_read_from_the_file_name() {
    let (d, t) = pile(&sales_sql(YEAR, ""), &[("sales_2023.csv", Y23), ("sales_2024.csv", Y24)]);
    let f = fit(&d.path().join("sales_2023.csv"), &t, Limits::default()).unwrap();
    assert!(f.review.is_none(), "{:?}", f.review);
    assert!(
        f.spec.transforms.iter().any(|t| matches!(t,
            Transform::SourceName { name, from: SourcePart::FileStem, pattern: Some(p) } if name == "year" && p == r"(\d{4})$")),
        "{:?}",
        f.spec.transforms
    );
    assert!(f.notes.iter().any(|n| n.contains("`year`: read from the file name") && n.contains("from = 'file_stem'")), "{:?}", f.notes);

    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("year<-the file name") && !out.contains("REVIEW"), "{out}");
    assert!(!out.contains("`year`"), "a name-derived column is not a unit to compare: {out}");
    let (ok, out) = tdy_in(
        d.path(),
        &["query", "SELECT year, sum(amount) FROM dataset('t.tdy.sql') GROUP BY year ORDER BY year", "--format", "csv"],
    );
    assert!(ok && out.contains("2023,14.50") && out.contains("2024,13.25"), "{out}");
}

/// The whole name with no pattern, and the name with its extension.
#[test]
fn without_a_pattern_the_whole_name_is_the_value() {
    for (part, want) in [("file_stem", "bern"), ("file_name", "bern.csv")] {
        let sql = format!(
            "CREATE TABLE t (branch TEXT NOT NULL OPTIONS(from = '{part}'), amount BIGINT NOT NULL) WITH (files = '*.csv');"
        );
        let (d, _) = pile(&sql, &[("bern.csv", "amount\n1\n2\n")]);
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok, "{out}");
        let (ok, out) = tdy_in(d.path(), &["query", "SELECT DISTINCT branch FROM dataset('t.tdy.sql')", "--format", "csv"]);
        assert!(ok && out.lines().any(|l| l == want), "{part}: {out}");
    }
}

/// A name the pattern does not match, one it takes nothing from, and a
/// value that is not the declared type each refuse the member, naming the
/// file name — an empty or wrong year on one member of twelve is the
/// outcome this exists to prevent.
#[test]
fn a_name_that_does_not_give_the_value_refuses_the_member() {
    let (d, t) = pile(&sales_sql(YEAR, ""), &[("sales_latest.csv", Y23)]);
    let g = gaps(fit(&d.path().join("sales_latest.csv"), &t, Limits::default()).unwrap_err());
    assert!(g.contains("does not match the file name") && g.contains("sales_latest"), "{g}");

    let optional = r"year BIGINT NOT NULL OPTIONS(from = 'file_stem', pattern = '(\d{4})?$'), ";
    let t = Target::parse(&sales_sql(optional, "")).unwrap();
    let g = gaps(fit(&d.path().join("sales_latest.csv"), &t, Limits::default()).unwrap_err());
    assert!(g.contains("takes nothing from the file name"), "{g}");

    let word = "year BIGINT NOT NULL OPTIONS(from = 'file_stem'), ";
    let t = Target::parse(&sales_sql(word, "")).unwrap();
    let g = gaps(fit(&d.path().join("sales_latest.csv"), &t, Limits::default()).unwrap_err());
    assert!(g.contains("the file name") && g.contains("sales_latest"), "{g}");

    // The pile says so too, and writes no lock.
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("GAP") && out.contains("does not match the file name"), "{out}");
    assert!(!d.path().join("t.tdy.lock").exists());
}

/// A file that holds a column by the declared name is not read: the
/// declaration says the name, the file says a column, and tdy does not pick.
#[test]
fn a_file_with_a_column_of_that_name_is_refused() {
    let (d, t) = pile(&sales_sql(YEAR, ""), &[("sales_2023.csv", "year;region;amount\n1999;Bern;10.50\n")]);
    let g = gaps(fit(&d.path().join("sales_2023.csv"), &t, Limits::default()).unwrap_err());
    assert!(g.contains("has a column named `year` itself"), "{g}");
}

/// A date in the name is read as a date, by the layouts a column's values
/// are read by.
#[test]
fn the_value_is_typed_as_declared() {
    let sql = r"CREATE TABLE t (day DATE NOT NULL OPTIONS(from = 'file_stem', pattern = '(\d{4}-\d{2}-\d{2})'), n BIGINT NOT NULL) WITH (files = '*.csv');";
    let (d, _) = pile(sql, &[("export_2024-03-01.csv", "n\n1\n")]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT day + INTERVAL '1 day' AS next FROM dataset('t.tdy.sql')", "--format", "csv"]);
    assert!(ok && out.contains("2024-03-02"), "{out}");
}

/// What the declaration may not say.
#[test]
fn the_declaration_is_checked_when_the_target_is_parsed() {
    let col = |opts: &str| format!("CREATE TABLE t (y TEXT OPTIONS({opts}), n BIGINT) WITH (files = '*.csv');");
    assert!(refused(&col("pattern = '(x)'")).contains("not read from one"));
    assert!(refused(&col("from = 'file_name', pattern = '('")).contains("not a regular expression"));
    assert!(refused(&col("from = 'file_name', pattern = '(a)(b)'")).contains("2 capture groups"));
    assert!(refused(&col("from = 'file_name', matches = 'Jahr'")).contains("matches says how a column of the file is read"));
    assert!(refused(&col("from = 'file_name', if_missing = 'null'")).contains("if_missing"));
    assert!(refused(&col("from = 'file_name', from = 'sheet'")).contains("from is set more than once"));
    assert!(refused(&col("from = 'file_name', from = 'header'")).contains("from is set more than once"));
    assert!(refused(&col("from = 'path'")).contains("'file_name'"));
    assert!(refused("CREATE TABLE t (y TEXT OPTIONS(from = 'file_name')) WITH (files = '*.csv');")
        .contains("at least one column the files hold"));
}

/// The declaration is enforced and is part of what the proofs are about.
#[test]
fn conformance_holds_a_column_to_its_declared_source() {
    let (d, t) = pile(&sales_sql(YEAR, ""), &[("sales_2023.csv", Y23)]);
    let spec = fit(&d.path().join("sales_2023.csv"), &t, Limits::default()).unwrap().spec;
    assert!(tdy::conform::conforms(&spec, &t).is_ok());
    let mut other = spec.clone();
    for tr in &mut other.transforms {
        if let Transform::SourceName { pattern, .. } = tr {
            *pattern = Some(r"(\d{2})$".to_string());
        }
    }
    let e = tdy::conform::conforms(&other, &t).expect_err("another pattern");
    assert!(e.iter().any(|m| matches!(m, Mismatch::Source { column, .. } if column == "year")), "{e:?}");
    assert!(e[0].message().contains("enforced"), "{}", e[0].message());

    let two = Target::parse(&sales_sql(&YEAR.replace("{4}", "{2}"), "")).unwrap();
    assert_ne!(tdy::lockfile::target_hash(&t), tdy::lockfile::target_hash(&two));
    let plain = Target::parse(&sales_sql("year BIGINT NOT NULL, ", "")).unwrap();
    assert_ne!(tdy::lockfile::target_hash(&t), tdy::lockfile::target_hash(&plain));
}

/// Changed or retracted, tdy's own plan is made anew, under both plan
/// storages. A retracted declaration leaves a plan that still conforms.
#[test]
fn a_changed_declaration_plans_the_member_again() {
    for plans in ["", ", plans = 'lock'"] {
        let (d, _) = pile(&sales_sql(YEAR, plans), &[("sales_2023.csv", Y23)]);
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok, "{plans}: {out}");
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && out.contains("(existing spec)"), "{plans}: unchanged, the plan is reused: {out}");

        redeclare(d.path(), &sales_sql(&YEAR.replace("{4}", "{2}"), plans));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && !out.contains("(existing spec)"), "{plans}: another pattern: {out}");
        let (ok, out) = tdy_in(d.path(), &["query", "SELECT DISTINCT year FROM dataset('t.tdy.sql')", "--format", "csv"]);
        assert!(ok && out.lines().any(|l| l == "23"), "{plans}: {out}");

        redeclare(d.path(), &sales_sql("year BIGINT NOT NULL, ", plans));
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok && out.contains("GAP") && !out.contains("(existing spec)"), "{plans}: retracted: {out}");
    }
}

/// A person's sidecar that makes the column another way is theirs: held to
/// the declaration and named, never re-planned.
#[test]
fn a_hand_written_sidecar_without_the_column_contradicts() {
    let (d, _) = pile(&sales_sql(YEAR, ""), &[("sales_2023.csv", Y23)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let side = d.path().join("sales_2023.csv.tdy.toml");
    let text = std::fs::read_to_string(&side).unwrap();
    assert!(text.contains(r"pattern = '(\d{4})$'"), "{text}");
    std::fs::write(&side, text.replace(r"pattern = '(\d{4})$'", r"pattern = '(\d{3})$'")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["validate", "sales_2023.csv", "--stamp"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("CONTRADICTS") && out.contains("from = 'file_stem'"), "{out}");
}

/// Beside a declared wide reading: the year from the name, the months from
/// the header.
#[test]
fn a_named_column_beside_a_wide_reading() {
    let sql = r"CREATE TABLE t (year BIGINT NOT NULL OPTIONS(from = 'file_stem', pattern = '(\d{4})'), kanton TEXT NOT NULL, monat TEXT NOT NULL OPTIONS(from = 'header', keys = 'Jan, Feb'), umsatz BIGINT OPTIONS(from = 'cells')) WITH (files = '*.csv');";
    let (d, _) = pile(sql, &[("u2021.csv", "kanton;Jan;Feb\nZH;10;20\nBE;30;40\n"), ("u2022.csv", "kanton;Jan;Feb\nZH;1;2\n")]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(
        d.path(),
        &["query", "SELECT year, monat, sum(umsatz) FROM dataset('t.tdy.sql') GROUP BY year, monat ORDER BY 1, 2", "--format", "csv"],
    );
    assert!(ok && out.contains("2021,Feb,60") && out.contains("2021,Jan,40") && out.contains("2022,Feb,2"), "{out}");
}

/// `from = 'sheet'`: a workbook with a sheet per quarter becomes one member
/// per sheet, each carrying its sheet's name; a workbook where one sheet
/// fits carries that sheet's. A text file has no sheet and is refused.
#[test]
fn a_column_is_read_from_the_sheet_name() {
    let d = tempfile::TempDir::new().unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    std::fs::copy(data.join("sheet_frames_two_fit.xlsx"), d.path().join("2025.xlsx")).unwrap();
    std::fs::copy(data.join("sheet_frames_one_fits.xlsx"), d.path().join("2024.xlsx")).unwrap();
    let sql = "CREATE TABLE t (quarter TEXT NOT NULL OPTIONS(from = 'sheet'), \
               month DATE NOT NULL OPTIONS(matches = 'Datum'), region TEXT NOT NULL OPTIONS(matches = 'Region'), \
               amount DECIMAL(14,2) NOT NULL OPTIONS(matches = 'Betrag')) WITH (files = '*.xlsx', date_order = 'dmy');";
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("quarter<-the sheet name"), "{out}");
    let (ok, out) = tdy_in(
        d.path(),
        &["query", "SELECT quarter, count(*) FROM dataset('t.tdy.sql') GROUP BY quarter ORDER BY quarter", "--format", "csv"],
    );
    assert!(ok && out.contains("Q1,") && out.contains("Q2,") && out.contains("Daten,"), "{out}");

    let csv = "CREATE TABLE t (quarter TEXT NOT NULL OPTIONS(from = 'sheet'), n BIGINT NOT NULL) WITH (files = '*.csv');";
    let (c, t) = pile(csv, &[("m.csv", "n\n1\n")]);
    let g = gaps(fit(&c.path().join("m.csv"), &t, Limits::default()).unwrap_err());
    assert!(g.contains("not a workbook"), "{g}");
}

/// A block that holds none of the declared columns is not a table because
/// its file has a name: the name-derived column does not make it a member.
#[test]
fn a_named_column_alone_does_not_make_a_block_a_member() {
    let sql = r"CREATE TABLE t (year BIGINT NOT NULL OPTIONS(from = 'file_stem', pattern = '(\d{4})'), region TEXT OPTIONS(if_missing = 'null'), amount BIGINT OPTIONS(if_missing = 'null')) WITH (files = '*.csv');";
    let stacked = "a;b\n1;2\n3;4\n\nregion;amount\nBern;1\nZug;2\n";
    let (d, _) = pile(sql, &[("s2024.csv", stacked)]);
    // The first block is left out, which a person confirms; it is not a
    // second member of two rows of NULLs under a year.
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql", "--accept", "s2024.csv"]);
    assert!(ok && out.contains("lines 1–3 was not read") && !out.contains("s2024.csv#"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*), sum(amount) FROM dataset('t.tdy.sql')", "--format", "csv"]);
    assert!(ok && out.contains("2,3"), "{out}");
}
