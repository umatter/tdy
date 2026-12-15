//! One table written in sections: `section_labels`, and the declaration
//! that plans it (`OPTIONS(from = 'section_labels')`).
//!
//! A statistics office prints a table once per group and says which group
//! in a row that holds nothing but its label. Read as it stands, that row is
//! a record of nulls and the rows under it do not say whose they are; the
//! paired-files study needed window functions over `_row` for it, twice.
//!
//! The step is never inferred, because nothing in a file marks a one-cell
//! row as a label rather than a record whose values are missing. A target
//! declares the column; a `pattern` says which rows are labels, and without
//! one the member waits for a person to look at the labels it took.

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
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join("section_labels")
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

/// A `;` file under one header row, then `section_labels` and `more`.
fn hand(pattern: Option<&str>, more: Vec<Transform>) -> ParseSpec {
    let mut transforms = vec![
        Transform::PromoteHeader { rows: 1, join: " ".into() },
        Transform::SectionLabels { column: "Industry".into(), into: "sex".into(), pattern: pattern.map(str::to_string) },
    ];
    transforms.extend(more);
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
        transforms,
        columns: vec![col("sex", "sex", DType::Utf8), col("industry", "Industry", DType::Utf8), col("n", "N", DType::Int64)],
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

const SEX: &str = "sex TEXT NOT NULL OPTIONS(from = 'section_labels'), ";
const PINNED: &str = "sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$'), ";

fn emp_sql(sex: &str) -> String {
    format!("CREATE TABLE t ({sex}industry TEXT NOT NULL, n BIGINT NOT NULL) WITH (files = '*.csv');")
}

const TWO: &str = "Industry;N\nMen;\nFarming;6\nMining;15\nWomen;\nFarming;4\nMining;5\n";

// ---------------------------------------------------------------------------
// The step itself, hand-written
// ---------------------------------------------------------------------------

#[test]
fn a_label_row_becomes_the_value_of_the_rows_under_it() {
    let s = hand(None, vec![]);
    s.validate().unwrap();
    let b = run(&s, TWO).unwrap();
    assert_eq!(strings(&b, 0), ["Men", "Men", "Women", "Women"]);
    assert_eq!(strings(&b, 1), ["Farming", "Mining", "Farming", "Mining"]);
    assert_eq!(ints(&b, 2), [Some(6), Some(15), Some(4), Some(5)]);
}

/// Rows above the first label are in no section, and an all-empty row
/// (`;`, the spacer a CSV export writes) is left as empty as it was.
#[test]
fn rows_above_the_first_label_and_empty_rows_get_no_label() {
    let s = hand(None, vec![]);
    let b = run(&s, "Industry;N\nFarming;10\nMen;\nFarming;6\n;\nWomen;\nFarming;4\n").unwrap();
    assert_eq!(strings(&b, 0), ["<null>", "Men", "<null>", "Women"]);
    assert_eq!(strings(&b, 1), ["Farming", "Farming", "<null>", "Farming"]);

    // So `remove_empty` after it still removes the spacer.
    let s = hand(None, vec![Transform::RemoveEmpty {}]);
    s.validate().unwrap();
    let b = run(&s, "Industry;N\nMen;\nFarming;6\n;\nWomen;\nFarming;4\n").unwrap();
    assert_eq!(strings(&b, 0), ["Men", "Women"]);
}

/// With a pattern only a matching row is a label, the value is what the
/// group takes, and any other one-cell row stays a record.
#[test]
fn a_pattern_says_which_rows_are_labels_and_what_of_them() {
    let s = hand(Some(r"^(Men|Women)(?: \(\d+\))?$"), vec![]);
    s.validate().unwrap();
    let b = run(&s, "Industry;N\nMen (1);\nFarming;6\nFishing;\nWomen;\nFarming;4\n").unwrap();
    assert_eq!(strings(&b, 0), ["Men", "Men", "Women"]);
    assert_eq!(strings(&b, 1), ["Farming", "Fishing", "Farming"]);
    assert_eq!(ints(&b, 2), [Some(6), None, Some(4)]);
}

#[test]
fn two_labels_with_no_record_between_them_are_refused() {
    let e = run(&hand(None, vec![]), "Industry;N\n2019;\nMen;\nFarming;6\n").unwrap_err().to_string();
    assert!(e.contains("rows 1 (\"2019\") and 2 (\"Men\")"), "{e}");
    assert!(e.contains("Sections inside sections"), "{e}");
}

#[test]
fn a_label_with_nothing_under_it_is_refused() {
    let e = run(&hand(None, vec![]), "Industry;N\nMen;\nFarming;6\nNOTE: thousands;\n").unwrap_err().to_string();
    assert!(e.contains("row 3 (\"NOTE: thousands\") is a label with no record under it"), "{e}");
    assert!(e.contains("skip_rows"), "{e}");
}

#[test]
fn a_table_with_no_label_is_refused() {
    let e = run(&hand(None, vec![]), "Industry;N\nFarming;6\nMining;15\n").unwrap_err().to_string();
    assert!(e.contains("no row holds `Industry` and nothing else"), "{e}");
}

#[test]
fn the_new_column_may_not_shadow_one_the_file_has() {
    let e = run(&hand(None, vec![]), "Industry;N;sex\nMen;;\nFarming;6;m\n").unwrap_err().to_string();
    assert!(e.contains("already has a column by that name"), "{e}");
}

#[test]
fn a_one_column_table_has_no_label_rows() {
    let mut s = hand(None, vec![]);
    s.columns.truncate(2);
    let e = run(&s, "Industry\nMen\nFarming\n").unwrap_err().to_string();
    assert!(e.contains("one column"), "{e}");
}

/// What `validate()` refuses before a file is opened.
#[test]
fn the_spec_refuses_a_step_that_cannot_mean_what_it_says() {
    let errs = |s: &ParseSpec| s.validate().unwrap_err().join("\n");
    let label = |column: &str, into: &str, pattern: Option<&str>| Transform::SectionLabels {
        column: column.into(),
        into: into.into(),
        pattern: pattern.map(str::to_string),
    };
    let with = |ts: Vec<Transform>| ParseSpec { transforms: ts, ..hand(None, vec![]) };
    let header = || Transform::PromoteHeader { rows: 1, join: " ".into() };

    // Before the header is promoted, a title line holds one cell too.
    let e = errs(&with(vec![label("col_1", "sex", None), header()]));
    assert!(e.contains("section_labels must come after promote_header"), "{e}");
    // After a column filled in every row, no row holds one cell.
    let e = errs(&with(vec![
        header(),
        Transform::SourceName { name: "year".into(), from: SourcePart::FileStem, pattern: None },
        label("Industry", "sex", None),
    ]));
    assert!(e.contains("section_labels after source_name `year` finds no label"), "{e}");
    let e = errs(&with(vec![header(), label("Industry", "sex", None), label("Industry", "race", None)]));
    assert!(e.contains("section_labels appears twice"), "{e}");
    let e = errs(&with(vec![header(), label("Industry", "Industry", None)]));
    assert!(e.contains("under another name"), "{e}");
    let e = errs(&with(vec![header(), label("Industry", "sex", Some("("))]));
    assert!(e.contains("invalid regex"), "{e}");
    let e = errs(&with(vec![header(), label("Industry", "sex", Some("(a)(b)"))]));
    assert!(e.contains("2 capture groups"), "{e}");
}

/// The step adds a column to a header already fixed, so the streaming
/// executor hands such a spec to the materialising one.
#[test]
fn a_spec_with_section_labels_is_not_streamed() {
    assert!(!tdy::stream::can_stream(&hand(None, vec![])));
}

// ---------------------------------------------------------------------------
// The pile
// ---------------------------------------------------------------------------

/// Four members fit: three read through their label rows — a text file with
/// blank lines between sections, a sheet whose header the sniffer misses, a
/// text file with no blank lines — and one that holds a `Sex` column.
#[test]
fn the_pile_has_the_right_rows_and_totals() {
    let d = tempfile::TempDir::new().unwrap();
    for e in std::fs::read_dir(corpus()).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("emp") {
            std::fs::copy(e.path(), d.path().join(&name)).unwrap();
        }
    }
    let (ok, text) = tdy_in(d.path(), &["fit", "employed.tdy.sql"]);
    assert!(ok, "{text}");
    assert!(text.contains("4 of 4 file(s) fit"), "{text}");
    assert!(!text.contains("REVIEW"), "a declared pattern asks nobody:\n{text}");
    assert!(text.contains("emp-2021.csv             fits      sex<-\"Sex\""), "{text}");
    assert_eq!(text.matches("sex<-the section labels").count(), 3, "{text}");
    assert!(text.contains(r#"and not as records: "TOTAL", "Men", "Women""#), "{text}");
    // The sheet's header is found by the names the target declares, and the
    // note above the table is not a label.
    assert!(text.contains("skipped 3 leading row(s) before the header"), "{text}");
    assert_eq!(text.matches("notes under the table").count(), 2, "{text}");

    // Nothing is planned twice: the long member's plan stands too.
    let (ok, again) = tdy_in(d.path(), &["fit", "employed.tdy.sql"]);
    assert!(ok, "{again}");
    assert_eq!(again.matches("(existing spec)").count(), 4, "{again}");

    let (ok, text) = tdy_in(
        d.path(),
        &[
            "query",
            "SELECT sex, count(*) AS n, sum(employed) AS e, count(unemployed) AS u \
             FROM dataset('employed.tdy.sql') GROUP BY sex ORDER BY sex",
        ],
    );
    assert!(ok, "{text}");
    for row in ["| Men   | 8 | 162 | 7 |", "| TOTAL | 7 | 196 | 6 |", "| Total | 2 | 32  | 2 |", "| Women | 8 | 45  | 7 |"] {
        assert!(text.contains(row), "missing {row}\n{text}");
    }
}

#[test]
fn the_members_that_must_not_join_are_refused() {
    let target = Target::load(&corpus().join("employed.tdy.sql")).unwrap();
    let gaps = |name: &str| gaps_of(fit(&corpus().join(name), &target, Limits::default()).unwrap_err());

    let g = gaps("refused-two-labels.csv");
    assert_eq!(g.len(), 1, "the label rows left in the table are not a second problem: {g:?}");
    assert!(matches!(&g[0], Gap::Sections { column, why } if column == "sex" && why.contains("rows 1 (\"TOTAL\") and 2 (\"Men\")")), "{g:?}");

    let g = gaps("refused-no-sections.csv");
    assert!(matches!(&g[..], [Gap::Sections { why, .. }] if why.contains("nothing in this file is a section label")), "{g:?}");

    // `Mne` is no label under the pattern: a record, with no `Employed`.
    let g = gaps("refused-misspelt.csv");
    assert!(matches!(&g[..], [Gap::Untypable { column, why, .. }] if column == "employed" && why.contains("row 3")), "{g:?}");
}

// ---------------------------------------------------------------------------
// The declaration
// ---------------------------------------------------------------------------

/// Without a pattern the reading is planned and the member waits: which rows
/// it took for labels is listed, and a person looks.
#[test]
fn without_a_pattern_the_member_waits_on_a_person() {
    let (d, target) = pile(&emp_sql(SEX), &[("a.csv", TWO)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.spec.transforms.iter().any(|t| matches!(t,
        Transform::SectionLabels { column, into, pattern: None } if column == "Industry" && into == "sex")));
    let review = fitted.review.expect("no pattern says which rows are labels");
    assert!(review.contains("`sex` is read from the rows that hold only `Industry`"), "{review}");

    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && text.contains("REVIEW"), "{text}");
    assert!(text.contains(r#"2 row(s) holding only `Industry` are read as section labels"#), "{text}");
    assert!(text.contains(r#""Men", "Women""#), "{text}");
    let q = "SELECT sex, sum(n) AS s FROM dataset('t.tdy.sql') GROUP BY sex ORDER BY sex";
    let (ok, text) = tdy_in(d.path(), &["query", q]);
    assert!(!ok && text.contains("waiting on a human"), "{text}");

    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql", "--accept", "a.csv"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(d.path(), &["query", q]);
    assert!(ok && text.contains("| Men   | 21 |") && text.contains("| Women | 9  |"), "{text}");
}

#[test]
fn a_declared_pattern_asks_nobody() {
    let (d, target) = pile(&emp_sql(PINNED), &[("a.csv", TWO)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert_eq!(fitted.review, None);
    assert!(tdy::conform::conforms(&fitted.spec, &target).is_ok());
}

/// A member that holds the column binds it by name: the declaration is a
/// fallback, as the wide reading is.
#[test]
fn a_member_that_holds_the_column_binds_it_by_name() {
    let (d, target) = pile(&emp_sql(PINNED), &[("a.csv", "sex;Industry;N\nMen;Farming;6\nWomen;Farming;4\n")]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(!fitted.spec.transforms.iter().any(|t| matches!(t, Transform::SectionLabels { .. })));
    assert_eq!(fitted.review, None);
}

/// One-cell rows at the end with no record under them are not labels: they
/// are cut, as notes under a table are, and the note quotes the first.
#[test]
fn trailing_one_cell_rows_are_cut_as_notes() {
    let text = format!("{TWO}\nSource: labour force survey;\nNOTE: thousands;\n");
    let (d, target) = pile(&emp_sql(SEX), &[("a.csv", text.as_str())]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.spec.transforms.iter().any(|t| matches!(t, Transform::SkipRows { tail: 2, .. })), "{:?}", fitted.spec.transforms);
    assert!(
        fitted.notes.iter().any(|n| n.starts_with("notes under the table: the last 2 row(s) hold only `Industry`")
            && n.contains("Source: labour force survey")),
        "{:?}",
        fitted.notes
    );
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(b.num_rows(), 4);
}

/// The labels are typed like any other column's values.
#[test]
fn labels_are_typed_as_the_column_declares() {
    let sql = "CREATE TABLE t (year BIGINT NOT NULL OPTIONS(from = 'section_labels'), \
               industry TEXT NOT NULL, n BIGINT NOT NULL) WITH (files = '*.csv');";
    let (d, target) = pile(sql, &[("a.csv", "Industry;N\n2019;\nFarming;6\n2020;\nFarming;4\n")]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(ints(&b, 0), [Some(2019), Some(2020)]);

    std::fs::write(d.path().join("b.csv"), "Industry;N\n2019;\nFarming;6\nPreliminary;\nFarming;4\n").unwrap();
    let g = gaps_of(fit(&d.path().join("b.csv"), &target, Limits::default()).unwrap_err());
    assert!(matches!(&g[..], [Gap::Untypable { column, .. }] if column == "year"), "{g:?}");
}

/// Rows above the first label are NULL in a nullable column, and refuse the
/// member under NOT NULL.
#[test]
fn rows_above_the_first_label_need_a_nullable_column() {
    let text = "Industry;N\nFarming;10\nMen;\nFarming;6\n";
    let (d, target) = pile(&emp_sql(SEX), &[("a.csv", text)]);
    let g = gaps_of(fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap_err());
    assert!(matches!(&g[..], [Gap::Sections { why, .. }] if why.contains("the 1 row(s) above the first label (\"Men\")")), "{g:?}");

    let nullable = emp_sql("sex TEXT OPTIONS(from = 'section_labels'), ");
    let (d, target) = pile(&nullable, &[("a.csv", text)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(fitted.notes.iter().any(|n| n.contains("1 row(s) above the first label are in no section")), "{:?}", fitted.notes);
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(strings(&b, 0), ["<null>", "Men"]);
}

/// `if_missing = 'null'` beside it: a member with no sections and no column
/// is null-filled, as declared, and one with sections is read.
#[test]
fn a_declared_null_fill_covers_a_member_without_sections() {
    let sql = emp_sql("sex TEXT OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$', if_missing = 'null'), ");
    let (d, target) = pile(&sql, &[("a.csv", TWO), ("b.csv", "Industry;N\nFarming;10\n")]);
    let a = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert!(a.spec.transforms.iter().any(|t| matches!(t, Transform::SectionLabels { .. })));
    let b = fit(&d.path().join("b.csv"), &target, Limits::default()).unwrap();
    assert!(b.spec.transforms.iter().any(|t| matches!(t, Transform::Constant { name, .. } if name == "sex")));
}

/// Under the declaration a file is one table: its blank lines part sections.
/// Split at them, only the first section would have a header.
#[test]
fn a_sectioned_file_is_not_split_at_its_blank_lines() {
    let text = "Industry;N\nMen;\nFarming;6\nMining;15\n\nWomen;\nFarming;4\nMining;5\n";
    let (d, _) = pile(&emp_sql(PINNED), &[("a.csv", text)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("1 of 1 file(s) fit"), "{out}");
    assert!(!out.contains("was not read") && !out.contains("REVIEW"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["query", "SELECT count(*) AS c, sum(n) AS s FROM dataset('t.tdy.sql')"]);
    assert!(ok && out.contains("| 4 | 30 |"), "{out}");
}

/// Beside a declared wide reading: the labels are read first, and the new
/// column is carried through the unpivot.
#[test]
fn section_labels_beside_a_wide_reading() {
    let sql = "CREATE TABLE t (sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$'), \
               industry TEXT NOT NULL OPTIONS(matches = 'Industry'), \
               year BIGINT NOT NULL OPTIONS(from = 'header'), \
               n BIGINT NOT NULL OPTIONS(from = 'cells')) WITH (files = '*.csv');";
    let text = "Industry;2019;2020\nMen;;\nFarming;6;7\nWomen;;\nFarming;4;5\n";
    let (d, target) = pile(sql, &[("a.csv", text)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    assert_eq!(fitted.review, None);
    let b = spec_to_batch(&fitted.spec, &d.path().join("a.csv")).unwrap();
    assert_eq!(strings(&b, 0), ["Men", "Men", "Women", "Women"]);
    assert_eq!(ints(&b, 2), [Some(2019), Some(2020), Some(2019), Some(2020)]);
    assert_eq!(ints(&b, 3), [Some(6), Some(7), Some(4), Some(5)]);
}

#[test]
fn the_target_refuses_what_the_reading_cannot_mean() {
    let e = refused(
        "CREATE TABLE t (a TEXT OPTIONS(from = 'section_labels'), b TEXT OPTIONS(from = 'section_labels'), \
         n BIGINT) WITH (files = '*.csv')",
    );
    assert!(e.contains("declared on more than one column"), "{e}");
    let e = refused("CREATE TABLE t (a TEXT OPTIONS(from = 'section_labels', from = 'header'), n BIGINT) WITH (files = '*.csv')");
    assert!(e.contains("from is set more than once"), "{e}");
    let e = refused("CREATE TABLE t (a TEXT OPTIONS(from = 'section_labels', pointer = '/x'), n BIGINT) WITH (files = '*.csv')");
    assert!(e.contains("pointer cannot be declared together"), "{e}");
    let e = refused("CREATE TABLE t (a TEXT OPTIONS(from = 'section_labels', pattern = '(a)(b)'), n BIGINT) WITH (files = '*.csv')");
    assert!(e.contains("2 capture groups"), "{e}");
    let e = refused("CREATE TABLE t (a TEXT OPTIONS(pattern = 'x'), n BIGINT) WITH (files = '*.csv')");
    assert!(e.contains("'section_labels'"), "{e}");
}

#[test]
fn the_declaration_is_part_of_the_target_hash() {
    let h = |sex: &str| tdy::lockfile::target_hash(&Target::parse(&emp_sql(sex)).unwrap());
    assert_ne!(h("sex TEXT NOT NULL, "), h(SEX));
    assert_ne!(h(SEX), h(PINNED));
}

/// Conformance holds a spec's step to the declaration, and a changed or
/// retracted declaration plans tdy's own sidecars again.
#[test]
fn a_changed_or_retracted_declaration_replans_the_member() {
    let (d, target) = pile(&emp_sql(PINNED), &[("a.csv", TWO)]);
    let fitted = fit(&d.path().join("a.csv"), &target, Limits::default()).unwrap();
    let other = Target::parse(&emp_sql("sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men)$'), ")).unwrap();
    let m = tdy::conform::conforms(&fitted.spec, &other).unwrap_err();
    assert!(matches!(&m[..], [Mismatch::Sections { column, .. }] if column == "sex"), "{m:?}");

    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && !out.contains("REVIEW"), "{out}");
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("(existing spec)"), "{out}");

    // The pattern retracted: the same step now rests on a person.
    std::fs::write(d.path().join("t.tdy.sql"), emp_sql(SEX)).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("REVIEW") && !out.contains("(existing spec)"), "{out}");

    // The declaration retracted: no column of the file is `sex`.
    std::fs::write(d.path().join("t.tdy.sql"), emp_sql("sex TEXT NOT NULL, ")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("`sex` (TEXT): no column of this file binds"), "{out}");
}

/// Declared after a member was planned without it: a null fill conforms to
/// the new target too, and only a plan sees that the file has labels.
#[test]
fn a_declaration_added_later_replans_a_null_filled_member() {
    let before = emp_sql("sex TEXT OPTIONS(if_missing = 'null'), ").replace("n BIGINT NOT NULL", "n BIGINT");
    let (d, _) = pile(&before, &[("a.csv", TWO)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let (_, out) = tdy_in(d.path(), &["query", "SELECT count(*) AS c, count(sex) AS s FROM dataset('t.tdy.sql')"]);
    assert!(out.contains("| 6 | 0 |"), "the label rows are records as the file stands:\n{out}");

    let after = before.replace("if_missing = 'null'", "if_missing = 'null', from = 'section_labels', pattern = '^(Men|Women)$'");
    std::fs::write(d.path().join("t.tdy.sql"), after).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("sex<-the section labels"), "{out}");
    let (_, out) = tdy_in(d.path(), &["query", "SELECT count(*) AS c, count(sex) AS s FROM dataset('t.tdy.sql')"]);
    assert!(out.contains("| 4 | 4 |"), "{out}");
}

/// A person's sidecar holding the step, under a target that declares
/// nothing: the labels it takes are that person's claim, and the pile waits.
#[test]
fn a_hand_written_step_in_a_pile_needs_accepting() {
    let (d, _) = pile(&emp_sql(PINNED), &[("a.csv", TWO)]);
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{out}");
    let side = d.path().join("a.csv.tdy.toml");
    let manual = std::fs::read_to_string(&side).unwrap().replace("method = \"heuristic\"", "method = \"manual\"");
    assert!(manual.contains("op = \"section_labels\""), "{manual}");
    std::fs::write(&side, manual).unwrap();
    std::fs::write(d.path().join("t.tdy.sql"), emp_sql("sex TEXT NOT NULL, ")).unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok && out.contains("REVIEW") && out.contains("taken as labels"), "{out}");

    // And under a declaration of another pattern it contradicts the target.
    std::fs::write(
        d.path().join("t.tdy.sql"),
        emp_sql("sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men)$'), "),
    )
    .unwrap();
    let (ok, out) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(!ok && out.contains("CONTRADICTS"), "{out}");
}
