//! A list option's item may hold a comma: `matches = '"Sales, net", Umsatz'`.
//!
//! `matches`, `keys`, `na_values`, `files` and `exclude` are comma-separated
//! lists inside one SQL string, so a header cell that itself holds a comma
//! could not be named: the paired-files study met four such tables and
//! needed the sanitized spelling or a sidecar for each. An item in double
//! quotes is read as a CSV field is — whole, with `""` for a quote inside
//! it — and a quote that is not closed is refused rather than guessed at.

use std::path::Path;

use tdy::target::{list_item, list_literal, Target};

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

fn dir(files: &[(&str, &str)]) -> tempfile::TempDir {
    let d = tempfile::TempDir::new().unwrap();
    for (name, text) in files {
        std::fs::write(d.path().join(name), text).unwrap();
    }
    d
}

fn matches_of(list: &str) -> Vec<String> {
    let sql = format!("CREATE TABLE t (a TEXT OPTIONS(matches = '{list}')) WITH (files = '*.csv')");
    Target::parse(&sql).unwrap_or_else(|e| panic!("{list}: {e:#}")).columns[0].matches.clone()
}

fn refused(list: &str) -> String {
    let sql = format!("CREATE TABLE t (a TEXT OPTIONS(matches = '{list}')) WITH (files = '*.csv')");
    match Target::parse(&sql) {
        Ok(_) => panic!("accepted: {list}"),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn a_quoted_item_is_read_whole() {
    assert_eq!(matches_of(r#"Umsatz, "Sales, net""#), ["Umsatz", "Sales, net"]);
    assert_eq!(matches_of(r#""Sales, net",Umsatz"#), ["Sales, net", "Umsatz"]);
    // A quote inside a quoted item is doubled; outer spaces are kept.
    assert_eq!(matches_of(r#""12"" pipe, long""#), ["12\" pipe, long"]);
    assert_eq!(matches_of(r#"" padded ", x"#), [" padded ", "x"]);
}

/// Every list written before this reads as it did: a `"` that does not open
/// an item is an ordinary character, and empty items are dropped.
#[test]
fn a_plain_list_reads_as_before() {
    assert_eq!(matches_of("a, b ,,c"), ["a", "b", "c"]);
    assert_eq!(matches_of(r#"Rohr 12", x"#), ["Rohr 12\"", "x"]);
    assert_eq!(matches_of("Owner''s cut"), ["Owner's cut"]);
}

#[test]
fn a_quote_that_does_not_close_is_refused() {
    let e = refused(r#""Sales, net"#);
    assert!(e.contains("never closes"), "{e}");
    let e = refused(r#""Sales" net, x"#);
    assert!(e.contains("after the closing"), "{e}");
    let e = refused(r#""", x"#);
    assert!(e.contains("empty quoted item"), "{e}");
}

/// What `draft` and the workbench write is what the list reads back.
#[test]
fn a_written_item_reads_back_as_itself() {
    for item in ["Sales, net", "plain", "\"quoted\"", " padded", "12\" pipe", "a \"b\", c", "Owner's, cut"] {
        let back = matches_of(&list_literal(&[item, "other"]));
        assert_eq!(back, [item, "other"], "written as {}", list_item(item));
    }
    assert_eq!(list_item("plain"), "plain");
    assert_eq!(list_item("12\" pipe"), "12\" pipe");
}

#[test]
fn a_header_with_a_comma_binds_through_matches() {
    let d = dir(&[("a.csv", "Region,\"Sales, net\"\nNorth,100.50\nSouth,200.25\n")]);
    std::fs::write(
        d.path().join("t.tdy.sql"),
        "CREATE TABLE t (region TEXT NOT NULL, \
         sales DECIMAL(10,2) NOT NULL OPTIONS(matches = 'Umsatz, \"Sales, net\"')) \
         WITH (files = '*.csv');",
    )
    .unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    assert!(text.contains(r#"sales<-"Sales, net""#), "{text}");
    let (ok, text) = tdy_in(d.path(), &["query", "SELECT sum(sales) AS s FROM dataset('t.tdy.sql')"]);
    assert!(ok && text.contains("300.75"), "{text}");
}

/// Unquoted, the same list is two spellings and neither is the header: the
/// file is refused, as it always was.
#[test]
fn unquoted_the_comma_still_separates() {
    let d = dir(&[("a.csv", "Region,\"Sales, net\"\nNorth,100.50\n")]);
    std::fs::write(
        d.path().join("t.tdy.sql"),
        "CREATE TABLE t (region TEXT NOT NULL, \
         sales DECIMAL(10,2) NOT NULL OPTIONS(matches = 'Sales, net')) WITH (files = '*.csv');",
    )
    .unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok, "{text}");
}

#[test]
fn keys_with_commas_unpivot_exactly_the_listed_columns() {
    let d = dir(&[("w.csv", "Kanton;\"Q1, 2024\";\"Q2, 2024\";Total\nBern;1;2;3\nUri;4;5;9\n")]);
    std::fs::write(
        d.path().join("t.tdy.sql"),
        "CREATE TABLE t (kanton TEXT NOT NULL, \
         quarter TEXT NOT NULL OPTIONS(from = 'header', keys = '\"Q1, 2024\", \"Q2, 2024\"'), \
         n BIGINT NOT NULL OPTIONS(from = 'cells')) WITH (files = 'w.csv');",
    )
    .unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(
        d.path(),
        &["query", "SELECT count(*) AS c, sum(n) AS s, min(quarter) AS q FROM dataset('t.tdy.sql')"],
    );
    // 1+2+4+5: `Total` is not a key.
    assert!(ok && text.contains("| 4 | 12 | Q1, 2024 |"), "{text}");
}

#[test]
fn a_missing_value_token_may_hold_a_comma() {
    let d = dir(&[("a.csv", "region;n\nBern;1\nUri;\"n,a\"\n")]);
    std::fs::write(
        d.path().join("t.tdy.sql"),
        "CREATE TABLE t (region TEXT NOT NULL, n BIGINT OPTIONS(na_values = '\"n,a\"')) \
         WITH (files = '*.csv');",
    )
    .unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(d.path(), &["query", "SELECT count(*) AS c, count(n) AS k FROM dataset('t.tdy.sql')"]);
    assert!(ok && text.contains("| 2 | 1 |"), "{text}");
}

/// The unedited draft of a file whose headers hold a comma and an apostrophe
/// parses, and fits the file it was drawn from.
#[test]
fn the_draft_quotes_what_it_writes() {
    let d = dir(&[("a.csv", "Region,\"Sales, net\",\"Owner's cut\"\nNorth,100.50,1\nSouth,200.25,2\n")]);
    let (ok, sql) = tdy_in(d.path(), &["draft", "a.csv"]);
    assert!(ok, "{sql}");
    assert!(sql.contains(r#"matches = '"Sales, net"'"#), "{sql}");
    assert!(sql.contains("matches = 'Owner''s cut'"), "{sql}");
    let t = Target::parse(&sql).unwrap();
    assert!(t.columns.iter().any(|c| c.matches == ["Sales, net"]), "{sql}");
    std::fs::write(d.path().join("t.tdy.sql"), &sql).unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
}

/// A file whose name holds a comma can be listed and excluded.
#[test]
fn a_file_name_with_a_comma_can_be_listed() {
    let d = dir(&[("a,b.csv", "x\n1\n"), ("c.csv", "x\n2\n")]);
    let sql = "CREATE TABLE t (x BIGINT NOT NULL) WITH (files = '\"a,b.csv\", c.csv');";
    assert_eq!(Target::parse(sql).unwrap().files, ["a,b.csv", "c.csv"]);
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && text.contains("2 of 2"), "{text}");
}
