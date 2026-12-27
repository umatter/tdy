//! A header in several rows: `WITH (header_rows = 'N')`, and the keys a wide
//! reading takes from each of its rows (`from = 'header', row = 'k'`).
//!
//! A statistics office prints the year once, in a cell merged over that
//! year's quarters, and the quarters in the row under it. The paired-files
//! study needed a hand-written sidecar for every such table: the planner
//! promoted one header row, and a wide reading had one key.
//!
//! The height is never inferred — one row of names over a row of values and
//! two rows of header look the same — and a key is read from its own row of
//! the header, never by splitting the joined name: an empty cell leaves no
//! trace in a joined name, and a separator may be part of a cell.

use std::path::{Path, PathBuf};

use datafusion::arrow::array::{Array, Int64Array, StringArray};
use datafusion::arrow::record_batch::RecordBatch;
use tdy::config::Limits;
use tdy::conform::Mismatch;
use tdy::fit::{fit, FitError, Gap};
use tdy::provider::spec_to_batch;
use tdy::spec::*;
use tdy::target::Target;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join("header_rows")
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

/// A directory holding `files` and the target `sql` as `t.tdy.sql`.
fn pile(sql: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, Target) {
    let d = tempfile::TempDir::new().unwrap();
    for (name, text) in files {
        std::fs::write(d.path().join(name), text).unwrap();
    }
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    (d, Target::parse(sql).unwrap_or_else(|e| panic!("target must parse: {e:#}")))
}

fn refused(sql: &str) -> String {
    match Target::parse(sql) {
        Ok(_) => panic!("accepted: {sql}"),
        Err(e) => format!("{e:#}"),
    }
}

fn gaps_of(e: FitError) -> Vec<Gap> {
    match e {
        FitError::Gaps(g) => g,
        other => panic!("expected gaps, got: {other}"),
    }
}

fn strings(b: &RecordBatch, i: usize) -> Vec<String> {
    let a = b.column(i).as_any().downcast_ref::<StringArray>().unwrap();
    (0..a.len()).map(|i| if a.is_null(i) { "<null>".to_string() } else { a.value(i).to_string() }).collect()
}

fn ints(b: &RecordBatch, i: usize) -> Vec<Option<i64>> {
    let a = b.column(i).as_any().downcast_ref::<Int64Array>().unwrap();
    (0..a.len()).map(|i| if a.is_null(i) { None } else { Some(a.value(i)) }).collect()
}

fn col(name: &str, source: &str, dtype: DType) -> ColumnSpec {
    ColumnSpec { name: name.into(), source: Some(source.into()), dtype, nullable: true, parse: ValueParsing::default(), pointer: None }
}

fn level(row: u32, name: &str) -> HeaderLevel {
    HeaderLevel { row, name: name.into() }
}

/// A `;` file under a header of `rows` rows, unpivoted over `values` with
/// `levels`.
fn hand(rows: u32, values: &[&str], levels: Vec<HeaderLevel>) -> ParseSpec {
    ParseSpec {
        extraction: Extraction::Delimited {
            delimiter: ';',
            quote: Some('"'),
            escape: None,
            encoding: None,
            comment: None,
            ragged: RaggedPolicy::PadNulls,
            region: None,
        },
        transforms: vec![
            Transform::PromoteHeader { rows, join: " ".into() },
            Transform::Unpivot {
                id_columns: vec!["Region".into()],
                value_columns: values.iter().map(|v| v.to_string()).collect(),
                variable_name: "key".into(),
                value_name: "amount".into(),
                levels,
            },
        ],
        columns: vec![
            col("region", "Region", DType::Utf8),
            col("year", "year", DType::Int64),
            col("quarter", "quarter", DType::Utf8),
            col("amount", "amount", DType::Int64),
        ],
        confidence: None,
        notes: vec![],
    }
}

fn run(spec: &ParseSpec, text: &str) -> anyhow::Result<RecordBatch> {
    let d = tempfile::TempDir::new().unwrap();
    let p = d.path().join("f.csv");
    std::fs::write(&p, text).unwrap();
    spec_to_batch(spec, &p)
}

/// Two years side by side, each over its quarters.
const TWO_YEARS: &str = ";2020;;2021\nRegion;Q1;Q2;Q1\nBern;1;2;3\nVaud;4;5;6\n";

/// The pile's declaration, over `*.csv`.
const SALES: &str = "CREATE TABLE t (\
    region TEXT NOT NULL OPTIONS(matches = 'Region'), \
    year BIGINT NOT NULL OPTIONS(from = 'header', row = '1'), \
    quarter TEXT NOT NULL OPTIONS(from = 'header', row = '2', keys = 'Q1, Q2, Q3, Q4'), \
    amount BIGINT NOT NULL OPTIONS(from = 'cells')\
    ) WITH (files = '*.csv', header_rows = '2');";

// ---------------------------------------------------------------------------
// The executor: an unpivot that reads the header's rows
// ---------------------------------------------------------------------------

#[test]
fn each_level_is_the_header_rows_own_cell() {
    let s = hand(2, &["2020 Q1", "2020 Q2", "2021 Q1"], vec![level(1, "year"), level(2, "quarter")]);
    s.validate().unwrap();
    let b = run(&s, TWO_YEARS).unwrap();
    assert_eq!(strings(&b, 0), ["Bern", "Bern", "Bern", "Vaud", "Vaud", "Vaud"]);
    assert_eq!(ints(&b, 1), [Some(2020), Some(2020), Some(2021), Some(2020), Some(2020), Some(2021)]);
    assert_eq!(strings(&b, 2), ["Q1", "Q2", "Q1", "Q1", "Q2", "Q1"]);
    assert_eq!(ints(&b, 3), [Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)]);
}

/// A joined name does not say where one row's cell ends: `North West 1`
/// is `North West` over `1` here, and a split at the space would say
/// `North` over `West 1`.
#[test]
fn a_level_is_never_split_out_of_the_joined_name() {
    let mut s = hand(2, &["North West 1", "North West 2"], vec![level(1, "quarter"), level(2, "year")]);
    s.columns[1] = col("year", "year", DType::Int64);
    let b = run(&s, ";North West;\nRegion;1;2\nBern;7;8\n").unwrap();
    assert_eq!(strings(&b, 2), ["North West", "North West"]);
    assert_eq!(ints(&b, 1), [Some(1), Some(2)]);
}

/// The last header row is not filled rightward, and a cell that is empty
/// there is an empty value of its level — not the cell above, moved down.
#[test]
fn an_empty_header_cell_is_an_empty_value() {
    let s = hand(2, &["2020 Q1", "2020"], vec![level(1, "year"), level(2, "quarter")]);
    let b = run(&s, ";2020;\nRegion;Q1;\nBern;1;9\n").unwrap();
    assert_eq!(ints(&b, 1), [Some(2020), Some(2020)]);
    assert_eq!(strings(&b, 2), ["Q1", "<null>"]);
    assert_eq!(ints(&b, 3), [Some(1), Some(9)]);
}

#[test]
fn the_spec_refuses_levels_that_cannot_mean_what_they_say() {
    let errs = |s: &ParseSpec| s.validate().unwrap_err().join("\n");
    let with = |levels: Vec<HeaderLevel>| hand(2, &["2020 Q1"], levels);

    let e = errs(&with(vec![level(3, "year")]));
    assert!(e.contains("reads header row 3, and promote_header reads 2 row(s)"), "{e}");
    let e = errs(&with(vec![level(0, "year")]));
    assert!(e.contains("reads header row 0"), "{e}");
    let e = errs(&with(vec![level(1, "year"), level(1, "quarter")]));
    assert!(e.contains("header row 1 is a level twice"), "{e}");
    let e = errs(&with(vec![level(1, " ")]));
    assert!(e.contains("a level's `name` must not be blank"), "{e}");
    for taken in ["amount", "key", "Region"] {
        let e = errs(&with(vec![level(1, taken)]));
        assert!(e.contains(&format!("level `{taken}` is already a column of the output")), "{e}");
    }
    let e = errs(&with(vec![level(1, "year"), level(2, "year")]));
    assert!(e.contains("level `year` is already a column of the output"), "{e}");

    // No header was promoted: there are no rows to read a level from.
    let mut s = with(vec![level(1, "year")]);
    s.transforms.remove(0);
    let e = errs(&s);
    assert!(e.contains("no promote_header to read it from"), "{e}");
}

/// A column another step added was never under the header's rows.
#[test]
fn a_value_column_the_header_did_not_hold_has_no_level() {
    let mut s = hand(2, &["2020 Q1", "extra"], vec![level(1, "year"), level(2, "quarter")]);
    s.transforms.insert(1, Transform::Constant { name: "extra".into(), value: "7".into() });
    let e = format!("{:#}", run(&s, TWO_YEARS).unwrap_err());
    assert!(e.contains("reads header row 1 over `extra`"), "{e}");
}

/// The streaming executor keeps one header, not the rows it was made from.
#[test]
fn an_unpivot_with_levels_is_not_streamed() {
    assert!(tdy::stream::can_stream(&hand(2, &["2020 Q1"], vec![])));
    assert!(!tdy::stream::can_stream(&hand(2, &["2020 Q1"], vec![level(1, "year")])));
}

// ---------------------------------------------------------------------------
// The pile
// ---------------------------------------------------------------------------

/// Three members fit: a text file with the header at its top, one under a
/// title line and over a source line, and a sheet with merged header cells,
/// two years side by side and blank rows around the header.
#[test]
fn the_pile_has_the_right_rows_and_totals() {
    let d = tempfile::TempDir::new().unwrap();
    for e in std::fs::read_dir(corpus()).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("sales") {
            std::fs::copy(e.path(), d.path().join(&name)).unwrap();
        }
    }
    let (ok, text) = tdy_in(d.path(), &["fit", "sales.tdy.sql"]);
    assert!(ok, "{text}");
    assert!(text.contains("3 of 3 file(s) fit"), "{text}");
    assert!(!text.contains("REVIEW"), "the declaration asks nobody:\n{text}");
    assert_eq!(
        text.matches(
            "region<-\"Region\"  year<-header row 1 of 4 columns  quarter<-header row 2 of 4 columns  \
             amount<-the cells of 4 columns"
        )
        .count(),
        3,
        "{text}"
    );
    // `Total` is under a year too, and is no quarter.
    assert!(text.contains(r#"not unpivoted, and in no declared column: "2021 Total", "2022 Total""#), "{text}");
    assert!(text.contains("skipped 3 leading row(s) before the header"), "{text}");
    assert_eq!(text.matches("notes under the table").count(), 2, "{text}");

    let (ok, text) = tdy_in(
        d.path(),
        &[
            "query",
            "SELECT year, count(*) AS n, sum(amount) AS s FROM dataset('sales.tdy.sql') \
             GROUP BY year ORDER BY year",
        ],
    );
    assert!(ok, "{text}");
    for row in ["| 2019 | 12 | 142 |", "| 2020 | 8  | 164 |", "| 2021 | 6  | 105 |", "| 2022 | 6  | 117 |"] {
        assert!(text.contains(row), "missing {row}\n{text}");
    }
    let (ok, text) = tdy_in(
        d.path(),
        &["query", "SELECT count(*) AS n, sum(amount) AS s, count(DISTINCT quarter) AS q FROM dataset('sales.tdy.sql')"],
    );
    assert!(ok, "{text}");
    assert!(text.contains("| 32 | 528 | 4 |"), "a reader that also unpivoted `Total` reports 1056:\n{text}");
}

#[test]
fn the_members_that_must_not_join_are_refused() {
    let target = Target::load(&corpus().join("sales.tdy.sql")).unwrap();

    // One row of header: no two rows of this file are the declared header.
    let e = fit(&corpus().join("refused-one-row.csv"), &target, Limits::default()).unwrap_err();
    let FitError::Declared(why) = &e else { panic!("expected a declared refusal, got: {e}") };
    assert!(why.contains("the target declares header_rows = '2'"), "{why}");
    assert!(why.contains("Row 1 alone spells them: this member's header is one row"), "{why}");

    // 2023 over Q1 | Q2 | Q1 | Q2: one key twice.
    let g = gaps_of(fit(&corpus().join("refused-same-key.csv"), &target, Limits::default()).unwrap_err());
    assert!(
        matches!(&g[..], [Gap::Wide { column, why }] if column == "year"
            && why.contains(r#"the columns "2023 Q1" and "2023 Q1" hold the same header cells"#)
            && why.contains("(2023 | Q1)")),
        "{g:?}"
    );
}

// ---------------------------------------------------------------------------
// The declared height
// ---------------------------------------------------------------------------

/// With no wide reading, the declaration is about the names alone: each
/// column is called by its header cells, joined top to bottom.
#[test]
fn a_two_row_header_names_columns_by_both_rows() {
    let sql = "CREATE TABLE t (\
        region TEXT NOT NULL OPTIONS(matches = 'Region'), \
        net BIGINT NOT NULL OPTIONS(matches = 'Revenue net'), \
        gross BIGINT NOT NULL OPTIONS(matches = 'Revenue gross')\
        ) WITH (files = '*.csv', header_rows = '2');";
    let (d, target) = pile(
        sql,
        &[
            ("a.csv", ",Revenue,\nRegion,net,gross\nBern,10,12\nVaud,20,24\n"),
            ("b.csv", "Report 2021,,\n,Revenue,\nRegion,net,gross\nBern,11,13\n"),
        ],
    );
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
    assert!(fitted.spec.transforms.iter().any(|t| matches!(t, Transform::PromoteHeader { rows: 2, .. })));
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(strings(&b, 0), ["Bern", "Vaud"]);
    assert_eq!(ints(&b, 1), [Some(10), Some(20)]);
    assert_eq!(ints(&b, 2), [Some(12), Some(24)]);

    // Under a title line the header is found where the names are.
    let fitted = fit(&d.path().join("b.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.notes.iter().any(|n| n.contains("rows 2–3 are read as the header, as the target declares")), "{:?}", fitted.notes);
    let b = spec_to_batch(&fitted.spec, &d.path().join("b.csv")).unwrap();
    assert_eq!(ints(&b, 1), [Some(11)]);
}

/// The nearest rows are named with what they spell and what they do not.
#[test]
fn a_header_that_misses_a_declared_name_is_named() {
    let sql = "CREATE TABLE t (\
        region TEXT NOT NULL OPTIONS(matches = 'Region'), \
        net BIGINT NOT NULL OPTIONS(matches = 'Revenue net'), \
        gross BIGINT NOT NULL OPTIONS(matches = 'Revenue gross')\
        ) WITH (files = '*.csv', header_rows = '2');";
    let (d, target) = pile(sql, &[("a.csv", ",Revenue,\nRegion,net,brutto\nBern,10,12\nVaud,20,24\n")]);
    let e = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap_err();
    let FitError::Declared(why) = &e else { panic!("expected a declared refusal, got: {e}") };
    assert!(why.contains(r#"The nearest are rows 1–2, read as ["Region", "Revenue net", "Revenue brutto"]"#), "{why}");
    assert!(why.contains("which do not spell: `gross`"), "{why}");
}

/// Rows above the header that hold two or more fields are not read, and
/// whether they were data is a person's ruling — as under one header row.
#[test]
fn rows_above_the_header_that_look_like_data_are_a_review() {
    let (d, target) = pile(
        SALES,
        &[("a.csv", "Old;1;2\n;2020;\nRegion;Q1;Q2\nBern;1;2\nVaud;3;4\n")],
    );
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    let review = fitted.review.expect("a row above the header holds three fields");
    assert!(review.contains("1 of the 1 row(s) above the header on row 2 hold two or more fields"), "{review}");
}

/// Two tables stacked in one file, each under its own two rows of header,
/// are two members — as two tables under one row each are. The sniffer
/// frames a block with one header row at most; under a declared height a
/// block is a table when the declared header is found in it.
#[test]
fn stacked_tables_each_under_the_declared_header_are_members() {
    let text = ";2021;\nRegion;Q1;Q2\nBern;1;2\nVaud;3;4\nUri;5;6\n\n\
                ;2022;\nRegion;Q1;Q2\nBern;7;8\nVaud;9;10\nUri;11;12\n";
    let (d, _) = pile(SALES, &[("a.csv", text)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    assert!(out.contains("2 of 2 member(s) fit"), "{out}");
    assert!(out.contains("table 1 of 2 in this file, split at blank rows"), "{out}");
    for member in ["a.csv#1", "a.csv#2"] {
        let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql", "--accept", member]);
        assert!(ok, "{out}");
    }
    let (ok, out) = tdy_in(
        d.path(),
        &["query", "SELECT year, count(*) AS n, sum(amount) AS s FROM dataset('t.tdy.sql') GROUP BY year ORDER BY year"],
    );
    assert!(ok, "{out}");
    assert!(out.contains("| 2021 | 6 | 21 |") && out.contains("| 2022 | 6 | 57 |"), "{out}");
}

/// A workbook whose sheets each hold the table is one member per sheet, and
/// a declared `sheet` reads one of them.
#[test]
fn the_declared_header_is_found_on_a_sheet() {
    let d = tempfile::TempDir::new().unwrap();
    std::fs::copy(corpus().join("sales-2021-22.xlsx"), d.path().join("sales-2021-22.xlsx")).unwrap();
    let sql = std::fs::read_to_string(corpus().join("sales.tdy.sql")).unwrap();
    let sql = sql
        .replace("files = 'sales-*.csv, sales-*.xlsx'", "files = '*.xlsx'")
        .replace("header_rows = '2'", "header_rows = '2', sheet = 'Sales'");
    std::fs::write(d.path().join("t.tdy.sql"), &sql).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*) AS n, sum(amount) AS s FROM dataset('t.tdy.sql')"]);
    assert!(ok && out.contains("| 12 | 222 |"), "{out}");

    // Another sheet name: the workbook does not hold the declared sheet.
    std::fs::write(d.path().join("t.tdy.sql"), sql.replace("sheet = 'Sales'", "sheet = 'Umsatz'")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("Sales"), "{out}");
}

#[test]
fn the_target_refuses_a_height_it_cannot_mean() {
    let with = |n: &str| format!("CREATE TABLE t (a TEXT) WITH (files = '*.csv', header_rows = '{n}')");
    for n in ["1", "0", "9", "two", " 2", "02"] {
        let e = refused(&with(n));
        assert!(e.contains("is not a header height tdy reads"), "{n}: {e}");
    }
    assert_eq!(Target::parse(&with("2")).unwrap().header_rows, Some(2));
    assert_eq!(Target::parse(&with("8")).unwrap().header_rows, Some(8));
    assert_eq!(Target::parse("CREATE TABLE t (a TEXT) WITH (files = '*.csv')").unwrap().header_rows, None);
    let e = refused("CREATE TABLE t (a TEXT) WITH (files = '*.csv', header_rows = '2', header_rows = '3')");
    assert!(e.contains("`header_rows` is set more than once"), "{e}");
}

#[test]
fn the_declaration_is_enforced_against_a_spec() {
    let (d, target) = pile(SALES, &[("a.csv", TWO_YEARS)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    tdy::conform::conforms(&fitted.spec, &target).unwrap();

    // The same plan, promoting one row: not the declared reading.
    let mut one = fitted.spec.clone();
    for t in &mut one.transforms {
        if let Transform::PromoteHeader { rows, .. } = t {
            *rows = 1;
        }
    }
    let m = tdy::conform::conforms(&one, &target).unwrap_err();
    assert!(m.iter().any(|m| matches!(m, Mismatch::HeaderRows { declared: 2, got: Some(1) })), "{m:?}");
    let said = m.iter().map(|m| m.message()).collect::<Vec<_>>().join("\n");
    assert!(said.contains("the target declares header_rows = '2', the spec promotes a header of 1 row(s)"), "{said}");

    // A JSON member has no header rows: the declaration says nothing of it.
    let json = "CREATE TABLE t (region TEXT, amount BIGINT) WITH (files = '*.ndjson', header_rows = '2');";
    let (d, target) = pile(json, &[("a.ndjson", "{\"region\":\"Bern\",\"amount\":1}\n{\"region\":\"Vaud\",\"amount\":2}\n")]);
    let fitted = fit(&d.path().join("a.ndjson"), &target, Limits::default()).unwrap();
    tdy::conform::conforms(&fitted.spec, &target).unwrap();
}

#[test]
fn the_declarations_are_part_of_the_target_hash() {
    let hash = |sql: &str| tdy::lockfile::target_hash(&Target::parse(sql).unwrap());
    let base = hash(SALES);
    assert_ne!(base, hash(&SALES.replace("header_rows = '2'", "header_rows = '3'")));
    assert_ne!(
        base,
        hash(
            &SALES
                .replace("from = 'header', row = '1'", "from = 'header', row = '2'")
                .replace("from = 'header', row = '2', keys", "from = 'header', row = '1', keys")
        ),
        "which row a key is read from is what it means"
    );
    // A comment is not meaning.
    assert_eq!(base, hash(&format!("-- sales\n{SALES}")));
}

// ---------------------------------------------------------------------------
// Keys by header row
// ---------------------------------------------------------------------------

#[test]
fn the_target_refuses_rows_that_cannot_mean_what_they_say() {
    let t = |cols: &str, with: &str| format!("CREATE TABLE t (region TEXT, {cols}, amount BIGINT OPTIONS(from = 'cells')) WITH (files = '*.csv'{with})");
    let two = ", header_rows = '2'";

    let e = refused(&t("year BIGINT OPTIONS(from = 'header', row = '1')", ""));
    assert!(e.contains("row = '1' names a row of a header in several rows, and the target declares none"), "{e}");
    let e = refused(&t("year BIGINT OPTIONS(from = 'header', row = '3')", two));
    assert!(e.contains("row = '3' is past the declared header (header_rows = '2')"), "{e}");
    for bad in ["0", "x", " 1", "01"] {
        let e = refused(&t(&format!("year BIGINT OPTIONS(from = 'header', row = '{bad}')"), two));
        assert!(e.contains("is not a header row"), "{bad}: {e}");
    }
    let e = refused(&t("year BIGINT OPTIONS(matches = 'Year', row = '1')", two));
    assert!(e.contains("row says which row of the header a from = 'header' column reads"), "{e}");
    let e = refused(&t("year BIGINT OPTIONS(from = 'header', row = '1', row = '2')", two));
    assert!(e.contains("row is set more than once"), "{e}");

    // Two keys: each says its row, and no row is two columns.
    let e = refused(&t("year BIGINT OPTIONS(from = 'header', row = '1'), q BIGINT OPTIONS(from = 'header')", two));
    assert!(e.contains("column `q`: another from = 'header' column declares its row, so this one must too"), "{e}");
    let e = refused(&t("year BIGINT OPTIONS(from = 'header', row = '1'), q BIGINT OPTIONS(from = 'header', row = '1')", two));
    assert!(e.contains("columns `year` and `q` both read header row 1"), "{e}");
    // Without rows, a wide reading still has one key.
    let e = refused(&t("year BIGINT OPTIONS(from = 'header'), q BIGINT OPTIONS(from = 'header')", two));
    assert!(e.contains("from = 'header' is declared on 2 column(s)"), "{e}");

    // Some row has to say which columns are keys.
    let e = refused(&t("a TEXT OPTIONS(from = 'header', row = '1'), b TEXT OPTIONS(from = 'header', row = '2')", two));
    assert!(e.contains("is TEXT with no keys"), "{e}");
    Target::parse(&t("a BIGINT OPTIONS(from = 'header', row = '1'), b TEXT OPTIONS(from = 'header', row = '2')", two)).unwrap();
    Target::parse(&t("a TEXT OPTIONS(from = 'header', row = '1', keys = 'x, y'), b TEXT OPTIONS(from = 'header', row = '2')", two)).unwrap();
    // One key by row, and the other row left out, is a declaration too.
    Target::parse(&t("a BIGINT OPTIONS(from = 'header', row = '1')", two)).unwrap();
}

/// `row` on a column that is not `from = 'header'` is one mistake and is
/// reported as one. The checks over the header columns used to run whenever
/// any column carried a `row`, so with no header column at all the refusal was
/// followed by "every from = 'header' column () is TEXT with no keys": a
/// sentence about a list that was empty.
#[test]
fn a_row_on_a_column_that_is_not_a_header_column_is_one_refusal() {
    let not_one = "column `region`: row says which row of the header a from = 'header' \
                   column reads, and this column is not one";

    let e = refused(
        "CREATE TABLE t (region TEXT OPTIONS(row = '1'), amount BIGINT) \
         WITH (files = '*.csv', header_rows = '2')",
    );
    assert_eq!(e.lines().collect::<Vec<_>>(), [not_one], "{e}");

    // It does not stand in for the rows the header columns have to declare:
    // two keys with no row of their own are still one key too many.
    let e = refused(
        "CREATE TABLE t (region TEXT OPTIONS(row = '1'), \
         year BIGINT OPTIONS(from = 'header'), q BIGINT OPTIONS(from = 'header'), \
         amount BIGINT OPTIONS(from = 'cells')) WITH (files = '*.csv', header_rows = '2')",
    );
    assert!(e.contains(not_one), "{e}");
    assert!(e.contains("from = 'header' is declared on 2 column(s)"), "{e}");
    assert!(!e.contains("declares its row, so this one must too"), "{e}");
    assert!(!e.contains("is TEXT with no keys"), "{e}");
}

/// A typed row says which columns are keys; a TEXT row beside it takes what
/// its cells hold over those columns, and an empty cell is a NULL where the
/// column allows one.
#[test]
fn a_typed_row_decides_and_a_text_row_follows() {
    let sql = "CREATE TABLE t (\
        region TEXT NOT NULL OPTIONS(matches = 'Region'), \
        year BIGINT NOT NULL OPTIONS(from = 'header', row = '1'), \
        kind TEXT OPTIONS(from = 'header', row = '2'), \
        amount BIGINT NOT NULL OPTIONS(from = 'cells')\
        ) WITH (files = '*.csv', header_rows = '2');";
    // `All` has no cell in the second row: merged down, as a total is.
    let text = "Region;2020;;\n;All;Goods;Services\nBern;30;10;20\n";
    let (d, target) = pile(sql, &[("a.csv", text)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(ints(&b, 1), [Some(2020), Some(2020), Some(2020)]);
    assert_eq!(strings(&b, 2), ["All", "Goods", "Services"]);
    assert_eq!(ints(&b, 3), [Some(30), Some(10), Some(20)]);

    // The same header with nothing under 2020 in one column.
    let text = "Region;2020;;\n;;Goods;Services\nBern;30;10;20\n";
    let (d, target) = pile(sql, &[("a.csv", text)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(strings(&b, 2), ["<null>", "Goods", "Services"]);

    // NOT NULL, the empty cell refuses the member, naming the column.
    let strict = sql.replace("kind TEXT OPTIONS", "kind TEXT NOT NULL OPTIONS");
    let (d, target) = pile(&strict, &[("a.csv", text)]);
    let g = gaps_of(fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap_err());
    assert!(
        matches!(&g[..], [Gap::Wide { why, .. }] if why.contains(r#"the column "2020" would be unpivoted and holds nothing in header row 2"#)
            && why.contains("`kind` is NOT NULL")),
        "{g:?}"
    );
}

/// A column no declared row accepts is left out, and said so.
#[test]
fn a_column_the_rows_do_not_accept_is_left_out_with_a_note() {
    let (d, target) = pile(SALES, &[("a.csv", ";2020;;;n/a\nRegion;Q1;Q2;Total;Q1\nBern;1;2;3;4\n")]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    let note = fitted.notes.iter().find(|n| n.starts_with(tdy::fit::NOT_UNPIVOTED)).expect("a note");
    assert!(note.contains(r#""2020 Total", "n/a Q1""#), "{note}");
    assert!(note.contains("row 1 reads as `year` (BIGINT) and row 2 is among `quarter`'s `keys`"), "{note}");
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(ints(&b, 3), [Some(1), Some(2)]);
}

/// Two columns that differ only in a row no column is declared for are one
/// key twice, and the refusal names the way out.
#[test]
fn columns_alike_in_every_declared_row_are_refused() {
    let sql = "CREATE TABLE t (\
        region TEXT NOT NULL OPTIONS(matches = 'Region'), \
        year BIGINT NOT NULL OPTIONS(from = 'header', row = '1'), \
        amount BIGINT NOT NULL OPTIONS(from = 'cells')\
        ) WITH (files = '*.csv', header_rows = '2');";
    let (d, target) = pile(sql, &[("a.csv", TWO_YEARS)]);
    let g = gaps_of(fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap_err());
    assert!(
        matches!(&g[..], [Gap::Wide { why, .. }] if why.contains(r#"the columns "2020 Q1" and "2020 Q2" hold the same header cells in the declared row(s) (2020)"#)
            && why.contains("declare a column for it")),
        "{g:?}"
    );
}

/// Without `row`, the key is the header cell whole: both rows, joined.
#[test]
fn a_key_without_a_row_is_the_joined_name() {
    let sql = "CREATE TABLE t (\
        region TEXT NOT NULL OPTIONS(matches = 'Region'), \
        period TEXT NOT NULL OPTIONS(from = 'header', keys = '2020 Q1, 2020 Q2, 2021 Q1'), \
        amount BIGINT NOT NULL OPTIONS(from = 'cells')\
        ) WITH (files = '*.csv', header_rows = '2');";
    let (d, target) = pile(sql, &[("a.csv", TWO_YEARS)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(strings(&b, 1), ["2020 Q1", "2020 Q2", "2021 Q1", "2020 Q1", "2020 Q2", "2021 Q1"]);
}

/// The study's layout: a header in three rows over a table printed in
/// sections, with a total column whose last header row is empty.
#[test]
fn rows_of_the_header_beside_section_labels() {
    let sql = "CREATE TABLE t (\
        sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$'), \
        industry TEXT NOT NULL OPTIONS(matches = '\"Industry, sex\"'), \
        year BIGINT NOT NULL OPTIONS(from = 'header', row = '1'), \
        major TEXT NOT NULL OPTIONS(from = 'header', row = '2'), \
        minor TEXT OPTIONS(from = 'header', row = '3'), \
        n BIGINT NOT NULL OPTIONS(from = 'cells')\
        ) WITH (files = '*.csv', header_rows = '3');";
    let text = "Employed persons;;;\n\
                \"Industry, sex\";2020;;\n\
                ;Total;Service;\n\
                ;;Protective;Other\n\
                Men;;;\n\
                Farming;9;4;5\n\
                Mining;7;3;4\n\
                Women;;;\n\
                Farming;5;2;3\n\
                NOTE: annual averages;;;\n";
    let (d, target) = pile(sql, &[("a.csv", text)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(strings(&b, 0), ["Men", "Men", "Men", "Men", "Men", "Men", "Women", "Women", "Women"]);
    assert_eq!(strings(&b, 1)[..3], ["Farming", "Farming", "Farming"]);
    assert_eq!(ints(&b, 2), [Some(2020); 9]);
    assert_eq!(strings(&b, 3)[..3], ["Total", "Service", "Service"]);
    assert_eq!(strings(&b, 4)[..3], ["<null>", "Protective", "Other"]);
    assert_eq!(ints(&b, 5), [Some(9), Some(4), Some(5), Some(7), Some(3), Some(4), Some(5), Some(2), Some(3)]);
    // The note under the table holds no count, and is cut as notes are.
    assert!(fitted.notes.iter().any(|n| n.starts_with(tdy::fit::NOTES_UNDER)), "{:?}", fitted.notes);
}

/// A line under the table that every declared column can read is a record,
/// and the plan says so — under an unpivot and section labels too, where
/// the label rows are no rows of the table.
#[test]
fn a_note_read_as_a_record_is_said_under_an_unpivot() {
    let sql = "CREATE TABLE t (\
        sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$'), \
        industry TEXT NOT NULL OPTIONS(matches = 'Industry'), \
        year BIGINT NOT NULL OPTIONS(from = 'header', row = '1'), \
        kind TEXT NOT NULL OPTIONS(from = 'header', row = '2'), \
        n BIGINT OPTIONS(from = 'cells')\
        ) WITH (files = '*.csv', header_rows = '2');";
    let text = "Industry;2020;\n;A;B\nMen;;\nFarming;4;5\nWomen;;\nFarming;2;3\nNOTE: annual averages;;\n";
    let (d, target) = pile(sql, &[("a.csv", text)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    let note = fitted.notes.iter().find(|n| n.starts_with(tdy::fit::ONE_CELL_ROWS_READ)).expect("a note");
    assert!(note.contains("the last 1 row(s) hold one cell each (the first: \"NOTE: annual averages\")"), "{note}");
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(b.num_rows(), 6, "the note is read, twice: once per unpivoted column");
}

// ---------------------------------------------------------------------------
// Plans and reviews over time
// ---------------------------------------------------------------------------

/// A plan made under one height is not the reading of another, and one made
/// under a height no longer declared is made again.
#[test]
fn a_changed_or_retracted_height_replans_the_member() {
    let plain = "CREATE TABLE t (\
        region TEXT NOT NULL OPTIONS(matches = 'Region', matches = 'Revenue Region'), \
        net BIGINT NOT NULL OPTIONS(matches = 'Revenue net', matches = 'net')\
        ) WITH (files = '*.csv', header_rows = '2');";
    let (d, _) = pile(plain, &[("a.csv", "Revenue,\nRegion,net\nBern,10\nVaud,20\n")]);
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    let sidecar = std::fs::read_to_string(d.path().join("a.csv.tdy.toml")).unwrap();
    assert!(sidecar.contains("rows = 2"), "{sidecar}");
    let (ok, again) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && again.contains("(existing spec)"), "{again}");

    // Retracted: the title row is skipped and one row is the header.
    std::fs::write(d.path().join("t.tdy.sql"), plain.replace(", header_rows = '2'", "")).unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    assert!(!text.contains("(existing spec)"), "{text}");
    let sidecar = std::fs::read_to_string(d.path().join("a.csv.tdy.toml")).unwrap();
    assert!(sidecar.contains("rows = 1"), "{sidecar}");

    // Declared again at another height: no three rows are a header here.
    std::fs::write(d.path().join("t.tdy.sql"), plain.replace("header_rows = '2'", "header_rows = '3'")).unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok, "{text}");
    assert!(text.contains("the target declares header_rows = '3'"), "{text}");
}

/// Which header cells a hand-written unpivot takes is not in its column
/// names once the keys are rows of the header, so a person's sidecar keeps
/// its review; tdy's own plan of the same reading asks nobody.
#[test]
fn a_hand_written_unpivot_by_row_waits_on_a_person() {
    let (d, _) = pile(SALES, &[("a.csv", TWO_YEARS)]);
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !text.contains("REVIEW"), "{text}");

    let path = d.path().join("a.csv.tdy.toml");
    let sidecar = std::fs::read_to_string(&path).unwrap().replace("method = \"heuristic\"", "method = \"manual\"");
    std::fs::write(&path, sidecar).unwrap();
    let (ok, text) = tdy_in(d.path(), &["validate", "a.csv", "--stamp"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    assert!(text.contains("REVIEW"), "{text}");
    assert!(text.contains("unpivoted into `year`, `quarter`"), "{text}");
}
