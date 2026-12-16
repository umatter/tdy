//! Format and transform semantics, pinned with hand-written specs.
//!
//! `fixed_width` and most transform combinations had no test at all. These
//! tests are the contract: they say what each knob *means*, so that changing
//! the implementation has to be a deliberate act.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use datafusion::arrow::array::{
    Array, BooleanArray, Date32Array, Decimal128Array, Float64Array, Int64Array, StringArray,
    TimestampMicrosecondArray,
};
use datafusion::arrow::record_batch::RecordBatch;
use tempfile::TempDir;

use tdy::provider::spec_to_batch;
use tdy::spec::*;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn dir_file(dir: &TempDir, name: &str, body: &str) -> PathBuf {
    let p = dir.path().join(name);
    fs::write(&p, body).unwrap();
    p
}

fn strings(b: &RecordBatch, i: usize) -> Vec<String> {
    let a = b.column(i).as_any().downcast_ref::<StringArray>().unwrap();
    (0..a.len())
        .map(|i| if a.is_null(i) { "<null>".to_string() } else { a.value(i).to_string() })
        .collect()
}

fn ts_micros(b: &RecordBatch, i: usize) -> i64 {
    b.column(i)
        .as_any()
        .downcast_ref::<datafusion::arrow::array::TimestampMicrosecondArray>()
        .unwrap_or_else(|| panic!("column {i} is {:?}", b.column(i).data_type()))
        .value(0)
}

fn date_days(b: &RecordBatch, i: usize) -> i32 {
    b.column(i).as_any().downcast_ref::<Date32Array>().unwrap().value(0)
}

fn ints(b: &RecordBatch, i: usize) -> Vec<Option<i64>> {
    let a = b.column(i).as_any().downcast_ref::<Int64Array>().unwrap();
    (0..a.len()).map(|i| if a.is_null(i) { None } else { Some(a.value(i)) }).collect()
}

fn floats(b: &RecordBatch, i: usize) -> Vec<Option<f64>> {
    let a = b.column(i).as_any().downcast_ref::<Float64Array>().unwrap();
    (0..a.len()).map(|i| if a.is_null(i) { None } else { Some(a.value(i)) }).collect()
}

fn decimals(b: &RecordBatch, i: usize) -> Vec<Option<i128>> {
    let a = b.column(i).as_any().downcast_ref::<Decimal128Array>().unwrap();
    (0..a.len()).map(|i| if a.is_null(i) { None } else { Some(a.value(i)) }).collect()
}

fn col(name: &str, dtype: DType) -> ColumnSpec {
    ColumnSpec { name: name.into(), source: None, dtype, nullable: true, parse: ValueParsing::default(), pointer: None }
}

fn col_from(name: &str, source: &str, dtype: DType) -> ColumnSpec {
    ColumnSpec {
        name: name.into(),
        source: Some(source.into()),
        dtype,
        nullable: true,
        parse: ValueParsing::default(),
        pointer: None,
    }
}

fn spec(extraction: Extraction, transforms: Vec<Transform>, columns: Vec<ColumnSpec>) -> ParseSpec {
    ParseSpec { extraction, transforms, columns, confidence: None, notes: vec![] }
}

fn delim(d: char, ragged: RaggedPolicy) -> Extraction {
    Extraction::Delimited {
        delimiter: d,
        quote: Some('"'),
        escape: None,
        encoding: None,
        comment: None,
        ragged,
        region: None,
    }
}

// ---------------------------------------------------------------------------
// fixed_width
// ---------------------------------------------------------------------------

/// Offsets count CHARACTERS, not bytes. A fixed-width report is laid out by
/// what a human sees in a monospace font; an umlaut occupies one column there
/// but two bytes in UTF-8. Counting bytes shifts every field after the first
/// non-ASCII character — silently, into the neighbouring column.
#[test]
fn fixed_width_offsets_are_character_positions() {
    let dir = TempDir::new().unwrap();
    // columns:      0123456789|012
    let p = dir_file(&dir, "fw.txt", "Mueller   100\nMüller    200\nÖzil      -50\n");
    let s = spec(
        Extraction::FixedWidth {
            encoding: None,
            fields: vec![
                FixedField { name: "name".into(), start: 0, end: 10 },
                FixedField { name: "amount".into(), start: 10, end: 13 },
            ],
        },
        vec![],
        vec![col("name", DType::Utf8), col("amount", DType::Int64)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["Mueller", "Müller", "Özil"]);
    assert_eq!(ints(&b, 1), vec![Some(100), Some(200), Some(-50)]);
}

#[test]
fn fixed_width_short_lines_pad_rather_than_panic() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "short.txt", "abc\nabcdefghij\n");
    let s = spec(
        Extraction::FixedWidth {
            encoding: None,
            fields: vec![
                FixedField { name: "a".into(), start: 0, end: 3 },
                FixedField { name: "b".into(), start: 3, end: 20 },
            ],
        },
        vec![],
        vec![col("a", DType::Utf8), col("b", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["abc", "abc"]);
    assert_eq!(strings(&b, 1), vec!["<null>", "defghij"]);
}

// ---------------------------------------------------------------------------
// lines
// ---------------------------------------------------------------------------

#[test]
fn lines_skips_non_matching_by_default_and_errors_on_demand() {
    let dir = TempDir::new().unwrap();
    let body = "# banner\n2026-01-05 INFO up\nrubbish\n2026-01-05 WARN slow\n";
    let p = dir_file(&dir, "a.log", body);
    let pattern = r"^(?P<d>\d{4}-\d{2}-\d{2}) (?P<lvl>\w+) (?P<msg>.*)$";

    let skip = spec(
        Extraction::Lines {
            pattern: pattern.into(),
            encoding: None,
            on_no_match: NoMatchPolicy::Skip,
        },
        vec![],
        vec![col("lvl", DType::Utf8)],
    );
    let b = spec_to_batch(&skip, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["INFO", "WARN"]);

    let strict = spec(
        Extraction::Lines {
            pattern: pattern.into(),
            encoding: None,
            on_no_match: NoMatchPolicy::Error,
        },
        vec![],
        vec![col("lvl", DType::Utf8)],
    );
    let err = spec_to_batch(&strict, &p).unwrap_err();
    assert!(format!("{err:#}").contains("does not match"));
}

#[test]
fn lines_optional_groups_become_nulls_not_empty_strings() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "b.log", "GET /a 200\nGET /b\n");
    let s = spec(
        Extraction::Lines {
            pattern: r"^(?P<verb>\w+) (?P<path>\S+)(?: (?P<status>\d+))?$".into(),
            encoding: None,
            on_no_match: NoMatchPolicy::Skip,
        },
        vec![],
        vec![col("verb", DType::Utf8), col("status", DType::Int64)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 1), vec![Some(200), None]);
}

// ---------------------------------------------------------------------------
// json
// ---------------------------------------------------------------------------

#[test]
fn json_pointer_nested_values_and_missing_keys() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(
        &dir,
        "doc.json",
        r#"{"meta":{"v":1},"data":[
            {"id":1,"tags":["a","b"],"nested":{"k":2}},
            {"id":2,"extra":"late"}
        ]}"#,
    );
    let s = spec(
        Extraction::Json { lines: false, pointer: Some("/data".into()), record: false },
        vec![],
        vec![col("id", DType::Int64), col("tags", DType::Utf8), col("extra", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 0), vec![Some(1), Some(2)]);
    assert_eq!(strings(&b, 1), vec![r#"["a","b"]"#, "<null>"]);
    assert_eq!(strings(&b, 2), vec!["<null>", "late"]);
}

/// `record = true`: a document that is one object is one row. Hand-written,
/// as a sidecar would say it, with a column reaching into a nested object
/// through the `pointer` the sidecar has had since the shape slice.
#[test]
fn a_document_that_is_one_object_reads_as_one_row() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(
        &dir,
        "1-up-cap.json",
        r#"{"id":"1-up-cap","name":"1-up Cap","games":{"nh":{"sellPrice":{"currency":"bells","value":80}}}}"#,
    );
    let mut sell = col_from("sell", "games", DType::Int64);
    sell.pointer = Some("/nh/sellPrice/value".into());
    let mut missing = col_from("nl_sell", "games", DType::Int64);
    missing.pointer = Some("/nl/sellPrice/value".into());
    let s = spec(
        Extraction::Json { lines: false, pointer: None, record: true },
        vec![],
        vec![col("id", DType::Utf8), col("name", DType::Utf8), sell, missing],
    );
    s.validate().unwrap();
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(b.num_rows(), 1);
    assert_eq!(strings(&b, 0), vec!["1-up-cap"]);
    assert_eq!(strings(&b, 1), vec!["1-up Cap"]);
    assert_eq!(ints(&b, 2), vec![Some(80)]);
    assert_eq!(ints(&b, 3), vec![None], "a pointer that resolves to nothing is null");
}

/// `pointer` still selects where the object is.
#[test]
fn a_record_under_a_pointer_reads_that_object() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "wrapped.json", r#"{"meta":{"v":2},"data":{"id":7,"label":"x"}}"#);
    let s = spec(
        Extraction::Json { lines: false, pointer: Some("/data".into()), record: true },
        vec![],
        vec![col("id", DType::Int64), col("label", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 0), vec![Some(7)]);
    assert_eq!(strings(&b, 1), vec!["x"]);
}

#[test]
fn ndjson_keeps_large_integers_exact() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(
        &dir,
        "big.ndjson",
        "{\"id\":9007199254740993}\n{\"id\":9223372036854775807}\n",
    );
    let s = spec(
        Extraction::Json { lines: true, pointer: None, record: false },
        vec![],
        vec![col("id", DType::Int64)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 0), vec![Some(9007199254740993), Some(9223372036854775807)]);
}

// ---------------------------------------------------------------------------
// delimited edge cases
// ---------------------------------------------------------------------------

#[test]
fn ragged_policies_behave_as_documented() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "r.csv", "a,b,c\n1,2\n3,4,5,6\n");

    let strict = spec(delim(',', RaggedPolicy::Error), vec![], vec![col("col_1", DType::Utf8)]);
    assert!(spec_to_batch(&strict, &p).is_err(), "Error policy must reject ragged input");

    let pad = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("a", DType::Utf8), col("c", DType::Utf8)],
    );
    let b = spec_to_batch(&pad, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["1", "3"]);
    assert_eq!(strings(&b, 1), vec!["<null>", "5"]);

    let trunc = spec(
        delim(',', RaggedPolicy::TruncateExtra),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("a", DType::Utf8)],
    );
    assert!(spec_to_batch(&trunc, &p).is_ok());
}

#[test]
fn quoted_fields_with_delimiters_and_newlines() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "q.csv", "id,note\n1,\"a,b\nsecond\"\n2,\"say \"\"hi\"\"\"\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("id", DType::Int64), col("note", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(b.num_rows(), 2);
    assert_eq!(strings(&b, 1), vec!["a,b\nsecond", "say \"hi\""]);
}

#[test]
fn comment_lines_are_skipped() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "c.csv", "# note\na,b\n1,2\n# tail\n");
    let s = spec(
        Extraction::Delimited {
            delimiter: ',',
            quote: Some('"'),
            escape: None,
            encoding: None,
            comment: Some('#'),
            ragged: RaggedPolicy::PadNulls,
            region: None,
        },
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("a", DType::Int64)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 0), vec![Some(1)]);
}

#[test]
fn declared_encoding_is_honoured() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("latin.csv");
    // "name\nMüller\n" in windows-1252
    fs::write(&p, b"name\nM\xfcller\n").unwrap();
    let s = spec(
        Extraction::Delimited {
            delimiter: ',',
            quote: Some('"'),
            escape: None,
            encoding: Some("windows-1252".into()),
            comment: None,
            ragged: RaggedPolicy::PadNulls,
            region: None,
        },
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("name", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["Müller"]);
}

// ---------------------------------------------------------------------------
// transforms
// ---------------------------------------------------------------------------

#[test]
fn skip_rows_head_and_tail_then_multirow_header() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(
        &dir,
        "t.csv",
        "Report\nStand 2026\n,2025,\nRegion,Jan,Feb\nOst,1,2\nWest,3,4\nTotal,4,6\n",
    );
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![
            Transform::SkipRows { head: 2, tail: 1 },
            Transform::PromoteHeader { rows: 2, join: " ".into() },
        ],
        vec![
            // "Region" sits in the lower header row and has no year above it;
            // the month columns inherit the horizontally merged "2025".
            col_from("region", "Region", DType::Utf8),
            col_from("jan", "2025 Jan", DType::Int64),
            col_from("feb", "2025 Feb", DType::Int64),
        ],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["Ost", "West"]);
    assert_eq!(ints(&b, 1), vec![Some(1), Some(3)]);
    assert_eq!(ints(&b, 2), vec![Some(2), Some(4)]);
}

#[test]
fn fill_down_then_drop_rows_then_unpivot() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(
        &dir,
        "u.csv",
        "region,produkt,jan,feb\nOst,A,1,2\n,B,3,4\nZwischensumme,,4,6\nWest,A,5,6\n",
    );
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::FillDown { columns: vec!["region".into()], direction: Default::default() },
            Transform::DropRowsMatching {
                pattern: "(?i)^zwischensumme$".into(),
                column: Some("region".into()),
            },
            Transform::Unpivot {
                id_columns: vec!["region".into(), "produkt".into()],
                value_columns: vec!["jan".into(), "feb".into()],
                variable_name: "monat".into(),
                value_name: "wert".into(),
                levels: Vec::new(),
            },
        ],
        vec![
            col("region", DType::Utf8),
            col("monat", DType::Utf8),
            col("wert", DType::Int64),
        ],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(b.num_rows(), 6, "3 kept rows x 2 value columns");
    assert_eq!(strings(&b, 0), vec!["Ost", "Ost", "Ost", "Ost", "West", "West"]);
    assert_eq!(strings(&b, 1), vec!["jan", "feb", "jan", "feb", "jan", "feb"]);
    assert_eq!(
        ints(&b, 2),
        vec![Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)]
    );
}

#[test]
fn drop_rows_matching_without_a_column_tests_the_whole_row() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "d.csv", "a,b\n1,keep\n2,DROPME\n3,keep\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::DropRowsMatching { pattern: "DROPME".into(), column: None },
        ],
        vec![col("a", DType::Int64)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 0), vec![Some(1), Some(3)]);
}

#[test]
fn a_column_that_does_not_exist_names_the_available_ones() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "a,b\n1,2\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("nope", DType::Utf8)],
    );
    let msg = format!("{:#}", spec_to_batch(&s, &p).unwrap_err());
    assert!(msg.contains("nope"), "{msg}");
    assert!(msg.contains('a') && msg.contains('b'), "error should list available columns: {msg}");
}

// ---------------------------------------------------------------------------
// typed casting
// ---------------------------------------------------------------------------

#[test]
fn decimal_rounds_half_away_from_zero_in_both_directions() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "dec.csv", "v\n1.005\n-1.005\n2.344\n-2.346\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("v", DType::Decimal { precision: 12, scale: 2 })],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(decimals(&b, 0), vec![Some(101), Some(-101), Some(234), Some(-235)]);
}

#[test]
fn decimal_overflowing_the_declared_precision_is_an_error() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "over.csv", "v\n12345.67\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("v", DType::Decimal { precision: 5, scale: 2 })],
    );
    let msg = format!("{:#}", spec_to_batch(&s, &p).unwrap_err());
    assert!(msg.contains("exceeds") || msg.contains("precision"), "{msg}");
}

#[test]
fn month_year_dates_pin_to_the_first_of_the_month() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "m.csv", "d\n2025 Jan\n2025 Mar\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("d", DType::Date { format: "%Y %b".into() })],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    let a = b.column(0).as_any().downcast_ref::<Date32Array>().unwrap();
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
    let jan = chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    assert_eq!(a.value(0), (jan - epoch).num_days() as i32);
}

#[test]
fn an_impossible_date_is_an_error_with_the_row_number() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "bad.csv", "d\n2024-02-10\n2024-02-30\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("d", DType::Date { format: "%Y-%m-%d".into() })],
    );
    let msg = format!("{:#}", spec_to_batch(&s, &p).unwrap_err());
    assert!(msg.contains("row 2"), "error should point at the offending row: {msg}");
}

#[test]
fn value_cleanup_order_is_trim_replace_na_strip() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "v.csv", "v\n  CHF 1'200.00 \nk.A.\nCHF 0.00\n");
    let s = ParseSpec {
        extraction: delim(';', RaggedPolicy::PadNulls),
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![ColumnSpec {
            name: "v".into(),
            source: None,
            dtype: DType::Decimal { precision: 12, scale: 2 },
            nullable: true,
            parse: ValueParsing {
                na_values: vec!["k.A.".into()],
                strip: Some(r"^CHF\s*".into()),
                thousands_separator: Some('\''),
                ..Default::default()
            },
            pointer: None,
        }],
        confidence: None,
        notes: vec![],
    };
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(decimals(&b, 0), vec![Some(120000), None, Some(0)]);
}

#[test]
fn booleans_use_declared_tokens_case_insensitively() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "b.csv", "flag\nJa\nNEIN\nja\n");
    let s = ParseSpec {
        extraction: delim(';', RaggedPolicy::PadNulls),
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![ColumnSpec {
            name: "flag".into(),
            source: None,
            dtype: DType::Bool,
            nullable: true,
            parse: ValueParsing {
                true_values: vec!["ja".into()],
                false_values: vec!["nein".into()],
                ..Default::default()
            },
            pointer: None,
        }],
        confidence: None,
        notes: vec![],
    };
    let b = spec_to_batch(&s, &p).unwrap();
    let a = b.column(0).as_any().downcast_ref::<BooleanArray>().unwrap();
    assert_eq!(
        (0..3).map(|i| a.value(i)).collect::<Vec<_>>(),
        vec![true, false, true]
    );
}

#[test]
fn a_null_in_a_non_nullable_column_is_an_error() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "nn.csv", "k;v\na;1\nb;\n");
    let s = ParseSpec {
        extraction: delim(';', RaggedPolicy::PadNulls),
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![ColumnSpec {
            name: "v".into(),
            source: None,
            dtype: DType::Int64,
            nullable: false,
            parse: ValueParsing::default(),
            pointer: None,
        }],
        confidence: None,
        notes: vec![],
    };
    let msg = format!("{:#}", spec_to_batch(&s, &p).unwrap_err());
    assert!(msg.contains("non-nullable"), "{msg}");
}

/// A timestamp column labelled with a timezone must describe the same instant
/// it names. Arrow timestamps with a timezone are UTC instants, so a naive
/// "10:00" in +02:00 is 08:00 UTC. Anything else labels the data wrongly.
#[test]
fn timestamps_with_a_fixed_offset_are_converted_to_utc() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "ts.csv", "t\n2026-01-05 10:00:00\n");
    let s = spec(
        delim(';', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col(
            "t",
            DType::Timestamp { format: "%Y-%m-%d %H:%M:%S".into(), timezone: Some("+02:00".into()) },
        )],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    let a = b.column(0).as_any().downcast_ref::<TimestampMicrosecondArray>().unwrap();
    let expected = chrono::NaiveDate::from_ymd_opt(2026, 1, 5)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_micros();
    assert_eq!(a.value(0), expected);
}

// ---------------------------------------------------------------------------
// excel
// ---------------------------------------------------------------------------

fn make_xlsx(dir: &TempDir, script: &str) -> bool {
    let s = dir.path().join("mk.py");
    fs::write(&s, script).unwrap();
    Command::new("python3")
        .arg(&s)
        .arg(dir.path())
        .status()
        .map(|st| st.success())
        .unwrap_or(false)
}

#[test]
fn excel_sheet_selection_and_a1_range() {
    let dir = TempDir::new().unwrap();
    let ok = make_xlsx(
        &dir,
        r#"
import sys, os
from openpyxl import Workbook
d = sys.argv[1]
wb = Workbook()
cover = wb.active; cover.title = "Cover"; cover.append(["ignore me"])
data = wb.create_sheet("Daten")
data.append(["junk", "junk"])
data.append(["k", "v"])
data.append(["a", 1])
data.append(["b", 2])
wb.save(os.path.join(d, "sheets.xlsx"))
"#,
    );
    if !ok {
        eprintln!("skipping: python3/openpyxl unavailable");
        return;
    }
    let p = dir.path().join("sheets.xlsx");

    let by_name = spec(
        Extraction::Excel { sheet_name: Some("Daten".into()), sheet_index: None, range: None, region_ordinal: None },
        vec![
            Transform::SkipRows { head: 1, tail: 0 },
            Transform::PromoteHeader { rows: 1, join: " ".into() },
        ],
        vec![col("k", DType::Utf8), col("v", DType::Int64)],
    );
    let b = spec_to_batch(&by_name, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["a", "b"]);

    let by_index = spec(
        Extraction::Excel { sheet_name: None, sheet_index: Some(1), range: None, region_ordinal: None },
        vec![
            Transform::SkipRows { head: 1, tail: 0 },
            Transform::PromoteHeader { rows: 1, join: " ".into() },
        ],
        vec![col("v", DType::Int64)],
    );
    assert_eq!(ints(&spec_to_batch(&by_index, &p).unwrap(), 0), vec![Some(1), Some(2)]);

    let ranged = spec(
        Extraction::Excel {
            sheet_name: Some("Daten".into()),
            sheet_index: None,
            range: Some("A2:B4".into()),
            region_ordinal: None,
        },
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("v", DType::Int64)],
    );
    assert_eq!(ints(&spec_to_batch(&ranged, &p).unwrap(), 0), vec![Some(1), Some(2)]);
}

/// A blank row inside a sheet's body is a gap, not a record: the whole-sheet
/// read skips it, as a CSV reader skips a blank line and a region read skips
/// the one inside its window. Kept, it was an all-NULL row `count(*)`
/// counted — and here, with `fill_down`, a row that copied the state above
/// it. The skip happens where the framing ends (past the last
/// `skip_rows`/`promote_header` in the spec), so a title block's `skip_rows` keeps
/// counting the blank row inside it (row 3 here, as in `umsatz.xlsx`, whose
/// hand spec in `tests/e2e.rs` counts its own). A blank row has nothing for
/// `fill_down` to carry into the rows below it, and `drop_rows_matching`
/// judges each row alone, so skipping it before either changes no other
/// row. Excel materialises, so there is no streaming twin to compare.
#[test]
fn a_whole_sheet_read_skips_blank_body_rows_before_fill_down_and_drop() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/regions_statetable.xlsx");
    let s = spec(
        Extraction::Excel { sheet_name: Some("Hispanic".into()), sheet_index: None, range: None, region_ordinal: None },
        vec![
            Transform::SkipRows { head: 3, tail: 0 },
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::FillDown { columns: vec!["State".into()], direction: Default::default() },
            Transform::DropRowsMatching { pattern: "^United States$".into(), column: Some("State".into()) },
        ],
        vec![
            col_from("state", "State", DType::Utf8),
            col_from("workers", "All workers in the labor force", DType::Int64),
        ],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(
        strings(&b, 0),
        vec!["Alabama", "Alaska", "Arizona", "Arkansas", "California", "Colorado", "Connecticut", "Delaware", "Puerto Rico"]
    );
    assert_eq!(ints(&b, 1).iter().flatten().sum::<i64>(), 32816265 - 28391970);
    assert!(ints(&b, 1).iter().all(Option::is_some), "no all-NULL row: {:?}", ints(&b, 1));
}

#[test]
fn excel_missing_sheet_names_the_available_ones() {
    let dir = TempDir::new().unwrap();
    let ok = make_xlsx(
        &dir,
        r#"
import sys, os
from openpyxl import Workbook
wb = Workbook(); wb.active.title = "Only"; wb.active.append(["a"])
wb.save(os.path.join(sys.argv[1], "one.xlsx"))
"#,
    );
    if !ok {
        eprintln!("skipping excel_missing_sheet_names_the_available_ones: python3/openpyxl unavailable");
        return;
    }
    let p = dir.path().join("one.xlsx");
    let s = spec(
        Extraction::Excel { sheet_name: Some("Nope".into()), sheet_index: None, range: None, region_ordinal: None },
        vec![],
        vec![col("col_1", DType::Utf8)],
    );
    let msg = format!("{:#}", spec_to_batch(&s, &p).unwrap_err());
    assert!(msg.contains("Only"), "error should list available sheets: {msg}");
}

#[test]
fn excel_error_cells_are_visible_not_silently_empty() {
    let dir = TempDir::new().unwrap();
    let ok = make_xlsx(
        &dir,
        r##"
import sys, os
from openpyxl import Workbook
wb = Workbook(); ws = wb.active
ws.append(["v"]); ws.append(["#DIV/0!"]); ws.append([1])
wb.save(os.path.join(sys.argv[1], "err.xlsx"))
"##,
    );
    if !ok {
        eprintln!("skipping excel_error_cells_are_visible_not_silently_empty: python3/openpyxl unavailable");
        return;
    }
    let p = dir.path().join("err.xlsx");
    let s = spec(
        Extraction::Excel { sheet_name: None, sheet_index: None, range: None, region_ordinal: None },
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("v", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    let got = strings(&b, 0);
    assert!(
        got[0].to_ascii_uppercase().contains("DIV") || got[0].contains("ERR"),
        "an error cell must be visible in the output, got {got:?}"
    );
}

// ---------------------------------------------------------------------------
// float parsing under separator conventions
// ---------------------------------------------------------------------------

#[test]
fn float_with_declared_separators() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "f.csv", "v\n1.234,56\n-99,00\n");
    let s = ParseSpec {
        extraction: delim(';', RaggedPolicy::PadNulls),
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![ColumnSpec {
            name: "v".into(),
            source: None,
            dtype: DType::Float64,
            nullable: true,
            parse: ValueParsing {
                thousands_separator: Some('.'),
                decimal_separator: Some(','),
                ..Default::default()
            },
            pointer: None,
        }],
        confidence: None,
        notes: vec![],
    };
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(floats(&b, 0), vec![Some(1234.56), Some(-99.0)]);
}

/// What a `number-columns-repeated` run *means*, pinned with a hand-written
/// spec so the answer does not depend on what tier 1 makes of the file.
///
/// LibreOffice writes any run of identical or empty cells as a single
/// element with a repeat count, so this shape is ordinary rather than
/// exotic. If the run were ignored instead of expanded, the trailing 5 would
/// land in column B and every column after the gap would be silently wrong —
/// a table that still parses and still sums, to the wrong total.
#[test]
fn an_ods_repeated_cell_run_expands_to_the_columns_it_claims() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("legacy_formats_ods_sparse.ods");
    assert!(p.exists(), "missing fixture — run `python3 gen_fixtures.py`");

    let s = spec(
        Extraction::Excel { sheet_name: Some("Sparse".into()), sheet_index: None, range: None, region_ordinal: None },
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        ["a", "b", "c", "d", "e"].into_iter().map(|n| col(n, DType::Utf8)).collect(),
    );
    let b = spec_to_batch(&s, &p).unwrap();

    assert_eq!(b.num_rows(), 3, "number-rows-repeated did not expand to two rows");
    // The sparse row: 1, a three-cell empty run, then 5 in column E.
    assert_eq!(strings(&b, 0), vec!["1", "1", "1"]);
    assert_eq!(strings(&b, 1), vec!["<null>", "2", "2"]);
    assert_eq!(strings(&b, 2), vec!["<null>", "3", "3"]);
    assert_eq!(strings(&b, 3), vec!["<null>", "4", "4"]);
    assert_eq!(strings(&b, 4), vec!["5", "5", "5"], "the run swallowed column E");
}

/// `constant` adds a column the file does not have — the value in every row,
/// or nulls when the value is the empty string. It may only *add*: a name the
/// file already carries is refused, because shadowing a real column with an
/// invented one is a silent replacement of data.
#[test]
fn constant_adds_a_column_and_refuses_to_shadow_one() {
    use datafusion::arrow::array::StringArray;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("nov.csv");
    std::fs::write(&p, "Datum;Betrag\n30.11.2025;100\n30.11.2025;200\n").unwrap();

    let base = vec![Transform::PromoteHeader { rows: 1, join: " ".into() }];
    let mut with_constant = base.clone();
    with_constant.push(Transform::Constant { name: "quelle".into(), value: "export".into() });
    let s = spec(
        delim(';', RaggedPolicy::PadNulls),
        with_constant,
        vec![col("Datum", DType::Utf8), col("quelle", DType::Utf8)],
    );
    s.validate().expect("a constant column is a valid spec");
    let b = spec_to_batch(&s, &p).unwrap();
    let q = b.column(1).as_any().downcast_ref::<StringArray>().unwrap();
    assert!(b.num_rows() > 0);
    assert!((0..q.len()).all(|i| q.value(i) == "export"));

    // The null fill: an empty value is missing in every row.
    let mut null_fill = base.clone();
    null_fill.push(Transform::Constant { name: "quelle".into(), value: String::new() });
    let s = spec(
        delim(';', RaggedPolicy::PadNulls),
        null_fill,
        vec![col("quelle", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(b.column(0).null_count(), b.num_rows());

    // Shadowing is refused, loudly.
    let mut shadow = base;
    shadow.push(Transform::Constant { name: "Datum".into(), value: "x".into() });
    let s = spec(delim(';', RaggedPolicy::PadNulls), shadow, vec![col("Datum", DType::Utf8)]);
    let e = spec_to_batch(&s, &p).unwrap_err();
    assert!(format!("{e:#}").contains("shadow"), "{e:#}");
}

/// `fill_down` carries the last non-empty value downward; `direction = "up"`
/// carries it backward, which is the same layout with the label written at the
/// *bottom* of its group — French-language and some accounting exports.
///
/// Asserted as a pair on one file, because the two directions must disagree:
/// a test that only checked `up` would pass against an implementation that
/// ignored the field entirely.
#[test]
fn fill_down_and_fill_up_are_different_answers_to_the_same_file() {
    let dir = TempDir::new().unwrap();
    // `grp` is written once per group, at the bottom of it.
    let p = dir_file(&dir, "groups.csv", "grp,n\n,1\n,2\nNord,3\n,4\nSued,5\n");

    let build = |direction| {
        spec(
            delim(',', RaggedPolicy::Error),
            vec![
                Transform::PromoteHeader { rows: 1, join: " ".into() },
                Transform::FillDown { columns: vec!["grp".into()], direction },
            ],
            vec![col("grp", DType::Utf8), col("n", DType::Int64)],
        )
    };

    let up = build(FillDirection::Up);
    up.validate().expect("an upward fill is a valid spec");
    let b = spec_to_batch(&up, &p).unwrap();
    assert_eq!(
        strings(&b, 0),
        vec!["Nord", "Nord", "Nord", "Sued", "Sued"],
        "upward: each label reaches the rows above it"
    );

    // The same file filled the other way leaves the first two rows empty and
    // attaches row 4 to Nord — a different, equally valid reading, which is
    // exactly why the direction is declared rather than guessed.
    let b = spec_to_batch(&build(FillDirection::Down), &p).unwrap();
    assert_eq!(
        strings(&b, 0),
        // The two rows above the first label stay empty, and an empty cell is
        // a null once it is typed — the reading tdy gives a file whose groups
        // are labelled the other way round.
        vec!["<null>", "<null>", "Nord", "Nord", "Sued"],
        "downward: the label reaches the rows below it"
    );
}

// ---------------------------------------------------------------------------
// split_column: the operator the munging catalogue found had no home anywhere
// in tdy — Potter's Wheel's `Split`, tidyr's `separate`, Power Query's "Split
// Column by Delimiter". Closes catalogue gap D3.
// ---------------------------------------------------------------------------

fn split_spec(by: SplitBy, into: &[&str], on_short: ShortSplit) -> ParseSpec {
    let mut cols = vec![col("id", DType::Utf8)];
    cols.extend(into.iter().map(|n| col(n, DType::Utf8)));
    spec(
        delim(',', RaggedPolicy::Error),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SplitColumn {
                source: "name".into(),
                into: into.iter().map(|s| s.to_string()).collect(),
                by,
                on_short,
            },
        ],
        cols,
    )
}

#[test]
fn split_column_on_a_delimiter_replaces_the_column_in_place() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,\"Müller, Anna\"\n2,\"Meier, Jan\"\n");
    let s = split_spec(
        SplitBy::Delimiter { value: ", ".into() },
        &["last", "first"],
        ShortSplit::Error,
    );
    s.validate().expect("a two-part split is a valid spec");

    let b = spec_to_batch(&s, &p).unwrap();
    // The parts land where the source column was, in order, and the column
    // that followed it is still there.
    assert_eq!(
        b.schema().fields().iter().map(|f| f.name().as_str()).collect::<Vec<_>>(),
        vec!["id", "last", "first"]
    );
    assert_eq!(strings(&b, 1), vec!["Müller", "Meier"]);
    assert_eq!(strings(&b, 2), vec!["Anna", "Jan"]);
}

/// The remainder stays in the last part, which is what makes the operation
/// total: a value can never produce more parts than there are names for it, so
/// the only failure left to handle is *too few*.
#[test]
fn a_value_with_more_separators_than_parts_keeps_the_remainder() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,\"Müller, Anna, Dr.\"\n");
    let s = split_spec(
        SplitBy::Delimiter { value: ", ".into() },
        &["last", "first"],
        ShortSplit::Error,
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 1), vec!["Müller"]);
    assert_eq!(strings(&b, 2), vec!["Anna, Dr."]);
}

/// A value that does not split is an error naming the row by default. Padding
/// it silently is how a split loses the second half of every value that
/// happened to contain no separator.
#[test]
fn a_value_that_does_not_split_is_an_error_by_default() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,\"Müller, Anna\"\n2,Meier\n");
    let s = split_spec(
        SplitBy::Delimiter { value: ", ".into() },
        &["last", "first"],
        ShortSplit::Error,
    );
    let e = spec_to_batch(&s, &p).expect_err("row 2 has no separator");
    let msg = format!("{e:#}");
    assert!(msg.contains("row 2"), "the offending row: {msg}");
    assert!(msg.contains("Meier"), "the offending value: {msg}");
    assert!(msg.contains("on_short"), "and the declaration that allows it: {msg}");
}

/// Declared optional, the tail is null and the head survives — nothing is
/// invented and nothing is lost.
#[test]
fn a_declared_optional_tail_is_null_and_the_head_survives() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,\"Zürich, ZH\"\n2,Zürich\n");
    let s = split_spec(
        SplitBy::Delimiter { value: ", ".into() },
        &["city", "canton"],
        ShortSplit::Null,
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 1), vec!["Zürich", "Zürich"], "the head is kept, not nulled with the tail");
    assert_eq!(strings(&b, 2), vec!["ZH", "<null>"]);
}

/// Character offsets, not bytes — the same rule `fixed_width` follows, and for
/// the same reason: the umlaut before the cut would slide every later field.
#[test]
fn split_column_by_position_counts_characters() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,ZÜRICH8001\n2,GENÈVE1201\n");
    let s = split_spec(SplitBy::Positions { at: vec![6] }, &["ort", "plz"], ShortSplit::Error);
    s.validate().expect("one cut, two parts");

    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 1), vec!["ZÜRICH", "GENÈVE"]);
    assert_eq!(strings(&b, 2), vec!["8001", "1201"]);
}

#[test]
fn split_column_by_regex_uses_its_capture_groups_in_order() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,2024-Q3\n2,2025-Q1\n");
    let s = split_spec(
        SplitBy::Regex { pattern: r"^(\d{4})-Q([1-4])$".into() },
        &["jahr", "quartal"],
        ShortSplit::Error,
    );
    s.validate().expect("two groups, two names");

    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 1), vec!["2024", "2025"]);
    assert_eq!(strings(&b, 2), vec!["3", "1"]);
}

/// The assertion the whole conformance layer rests on, for this transform:
/// **`schema_of` is the schema execution really produces.** `schema_of` derives
/// it from `columns` alone, with no I/O — that is what lets `tdy check` prove a
/// spec lands on a target before reading a byte — while execution resolves each
/// column's source against the header the transforms left behind. A split that
/// rewrote rows but not the header would satisfy the first and fail the second,
/// so the two are compared here rather than either being checked alone.
#[test]
fn the_derived_schema_of_a_split_is_the_one_execution_produces() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "n.csv", "id,name\n1,\"Müller, Anna\"\n");
    let s = split_spec(
        SplitBy::Delimiter { value: ", ".into() },
        &["last", "first"],
        ShortSplit::Error,
    );

    let derived = tdy::engine::schema_of(&s).expect("a schema without touching a file");
    let executed = spec_to_batch(&s, &p).unwrap().schema();
    assert_eq!(
        derived.fields(),
        executed.fields(),
        "the schema proved against a target must be the schema the file yields"
    );
    assert_eq!(
        derived.fields().iter().map(|f| f.name().as_str()).collect::<Vec<_>>(),
        vec!["id", "last", "first"]
    );
}

// ---------------------------------------------------------------------------
// transpose: catalogue gap C8, the largest one the survey found. A file with
// variables down the left and observations across the top could not be read at
// all — `unpivot` turns wide into long but cannot make the first *column* into
// the header.
// ---------------------------------------------------------------------------

/// The layout every print-friendly export produces, read the only way it can
/// be read: flip it, then promote the row that used to be the first column.
#[test]
fn transpose_turns_a_report_layout_into_a_table() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(
        &dir,
        "report.csv",
        "Kennzahl,2021,2022,2023\nUmsatz,100,120,140\nKosten,80,85,95\n",
    );
    let s = spec(
        delim(',', RaggedPolicy::Error),
        vec![Transform::Transpose {}, Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![
            col("Kennzahl", DType::Utf8),
            col("Umsatz", DType::Int64),
            col("Kosten", DType::Int64),
        ],
    );
    s.validate().expect("transpose before promote_header is the right order");

    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(b.num_rows(), 3, "three years become three rows");
    assert_eq!(strings(&b, 0), vec!["2021", "2022", "2023"]);
    assert_eq!(ints(&b, 1), vec![Some(100), Some(120), Some(140)]);
    assert_eq!(ints(&b, 2), vec![Some(80), Some(85), Some(95)]);
    // And the point of the whole exercise: the numbers are typed, which they
    // could never be while each column held a label above its values.
    assert!(
        matches!(
            b.schema().field(1).data_type(),
            datafusion::arrow::datatypes::DataType::Int64
        ),
        "got {:?}",
        b.schema().field(1).data_type()
    );
}

/// A short row transposes to an empty cell in each column beyond it — which is
/// what the missing value was. Nothing is dropped and nothing is invented.
#[test]
fn transposing_a_ragged_report_fills_the_gaps_with_nothing() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "ragged.csv", "Kennzahl,2021,2022\nUmsatz,100,120\nKosten,80\n");
    let s = spec(
        delim(',', RaggedPolicy::PadNulls),
        vec![Transform::Transpose {}, Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("Kennzahl", DType::Utf8), col("Kosten", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["2021", "2022"]);
    assert_eq!(strings(&b, 1), vec!["80", "<null>"], "the row that stopped short leaves a null");
}

/// The order is not a style preference: a header established before the flip
/// runs the wrong way afterwards, so the spec would address names that no
/// longer exist. Refused in `validate`, before anything is read.
#[test]
fn a_transpose_after_a_header_is_refused() {
    let s = spec(
        delim(',', RaggedPolicy::Error),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }, Transform::Transpose {}],
        vec![col("a", DType::Utf8)],
    );
    let e = format!("{:?}", s.validate().expect_err("the order is wrong"));
    assert!(e.contains("before promote_header"), "{e}");

    let twice = spec(
        delim(',', RaggedPolicy::Error),
        vec![Transform::Transpose {}, Transform::Transpose {}],
        vec![col("a", DType::Utf8)],
    );
    let e = format!("{:?}", twice.validate().expect_err("two flips are no flip"));
    assert!(e.contains("table you started with"), "{e}");
}

// ---------------------------------------------------------------------------
// source_name: catalogue gap C9's derivable half. The period a monthly export
// covers is very often only in its filename, and `constant` could hand-write
// it per file only at the cost of the review gate firing on every member —
// the right gate for an arbitrary constant, the wrong one for a fact tdy can
// read off the path.
// ---------------------------------------------------------------------------

#[test]
fn source_name_reads_the_year_out_of_the_filename() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "umsatz_2025.csv", "region,betrag\nOst,100\nWest,200\n");
    let s = spec(
        delim(',', RaggedPolicy::Error),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SourceName {
                name: "jahr".into(),
                from: SourcePart::FileStem,
                pattern: Some(r"(\d{4})".into()),
            },
        ],
        vec![col("region", DType::Utf8), col("jahr", DType::Int64)],
    );
    s.validate().expect("one capture group, one column");

    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 0), vec!["Ost", "West"]);
    // Derived from the path, typed like any other column, on every row.
    assert_eq!(ints(&b, 1), vec![Some(2025), Some(2025)]);
}

/// Without a pattern the whole part is the value, which is the common case for
/// a per-canton or per-department pile.
#[test]
fn source_name_without_a_pattern_takes_the_whole_stem() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "zuerich.csv", "a\n1\n");
    let s = spec(
        delim(',', RaggedPolicy::Error),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SourceName {
                name: "kanton".into(),
                from: SourcePart::FileStem,
                pattern: None,
            },
        ],
        vec![col("a", DType::Int64), col("kanton", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(strings(&b, 1), vec!["zuerich"]);
}

/// A pattern that does not match is an error, not an empty column. A silently
/// empty `jahr` on one member of twelve is exactly the gap this exists to
/// prevent, and it is invisible in any single file.
#[test]
fn a_source_pattern_that_does_not_match_is_an_error() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "umsatz_final.csv", "a\n1\n");
    let s = spec(
        delim(',', RaggedPolicy::Error),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SourceName {
                name: "jahr".into(),
                from: SourcePart::FileStem,
                pattern: Some(r"(\d{4})".into()),
            },
        ],
        vec![col("a", DType::Int64), col("jahr", DType::Utf8)],
    );
    let e = format!("{:#}", spec_to_batch(&s, &p).expect_err("no year in that name"));
    assert!(e.contains("umsatz_final"), "the file it could not read: {e}");
    assert!(e.contains("constant"), "and the alternative, when it is not in the path: {e}");
}

/// It may only add. Shadowing a column the file already has would leave two
/// columns with one name and the projection binding whichever came first.
#[test]
fn source_name_refuses_to_shadow_a_real_column() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "x_2025.csv", "jahr,a\n1999,1\n");
    let s = spec(
        delim(',', RaggedPolicy::Error),
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SourceName {
                name: "jahr".into(),
                from: SourcePart::FileStem,
                pattern: Some(r"(\d{4})".into()),
            },
        ],
        vec![col("jahr", DType::Utf8)],
    );
    let e = format!("{:#}", spec_to_batch(&s, &p).expect_err("the file already has a jahr"));
    assert!(e.contains("may only add"), "{e}");
}
// ---------------------------------------------------------------------------
// Epoch timestamps (catalogue E21). Seconds already worked — `format = "%s"`
// is chrono's own epoch specifier and tdy passes the format straight through,
// which the catalogue got wrong. What was missing is the two scales chrono has
// no spelling for: the milliseconds JavaScript and Java hand out, and the
// microseconds some databases do.
// ---------------------------------------------------------------------------

fn epoch_spec(unit: Option<EpochUnit>, dtype: DType) -> ParseSpec {
    let mut c = col("ts", dtype);
    c.parse = ValueParsing { epoch: unit, ..Default::default() };
    spec(
        delim(',', RaggedPolicy::Error),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![c, col("v", DType::Int64)],
    )
}

/// The same instant written three ways reads as the same instant.
#[test]
fn every_epoch_scale_lands_on_the_same_instant() {
    let dir = TempDir::new().unwrap();
    let ts = DType::Timestamp { format: "%s".into(), timezone: None };
    let cases = [
        (EpochUnit::Seconds, "1748736000"),
        (EpochUnit::Milliseconds, "1748736000000"),
        (EpochUnit::Microseconds, "1748736000000000"),
    ];
    for (unit, written) in cases {
        let p = dir_file(&dir, &format!("{unit:?}.csv"), &format!("ts,v\n{written},1\n"));
        let s = epoch_spec(Some(unit), ts.clone());
        s.validate().unwrap_or_else(|e| panic!("{unit:?}: {e:?}"));
        let b = spec_to_batch(&s, &p).unwrap();
        assert_eq!(ts_micros(&b, 0), 1_748_736_000_000_000, "{unit:?}");
    }
}

/// Seconds need no option at all, which is worth pinning so nobody adds a
/// second way to say it.
#[test]
fn epoch_seconds_read_from_the_format_alone() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "s.csv", "ts,v\n1748736000,1\n");
    let s = epoch_spec(None, DType::Timestamp { format: "%s".into(), timezone: None });
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ts_micros(&b, 0), 1_748_736_000_000_000);
}

/// A `date` column truncates toward the epoch rather than rounding, so an
/// instant late in a day still belongs to that day.
#[test]
fn an_epoch_on_a_date_column_keeps_the_day_it_falls_in() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "d.csv", "ts,v\n1748822399,1\n"); // 2025-06-01T23:59:59Z
    let s = epoch_spec(Some(EpochUnit::Seconds), DType::Date { format: "%s".into() });
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(date_days(&b, 0), 20_240);
}

/// A format and an epoch are two claims about how to read one value. A sidecar
/// where they disagree says nothing true, so it is refused before anything runs.
#[test]
fn an_epoch_beside_a_calendar_format_is_refused() {
    let s = epoch_spec(
        Some(EpochUnit::Milliseconds),
        DType::Timestamp { format: "%Y-%m-%d".into(), timezone: None },
    );
    let e = format!("{:?}", s.validate().expect_err("two claims, one value"));
    assert!(e.contains("different claims"), "{e}");

    let text = epoch_spec(Some(EpochUnit::Seconds), DType::Utf8);
    let e = format!("{:?}", text.validate().expect_err("epoch means nothing for text"));
    assert!(e.contains("means nothing for a text"), "{e}");
}

/// An epoch is a count. A float in that column is a value somebody should look
/// at, not one to round into an instant.
#[test]
fn a_fractional_epoch_is_an_error_not_a_rounding() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "f.csv", "ts,v\n1748736000.5,1\n");
    let s = epoch_spec(
        Some(EpochUnit::Seconds),
        DType::Timestamp { format: "%s".into(), timezone: None },
    );
    let e = format!("{:#}", spec_to_batch(&s, &p).expect_err("not a whole number"));
    assert!(e.contains("whole number"), "{e}");
}

// ---------------------------------------------------------------------------
// remove_empty
// ---------------------------------------------------------------------------

/// `remove_empty` drops a row whose every cell is empty after trimming — the
/// `;;;` spacer an export writes between groups — and nothing else: a row
/// with one value left in it is a record, however sparse.
#[test]
fn remove_empty_drops_all_empty_rows_and_only_those() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "e.csv", "a;b;c\n1;x;2\n;;\n ; ;\n;y;\n3;z;4\n");
    let s = spec(
        delim(';', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }, Transform::RemoveEmpty {}],
        vec![col("a", DType::Int64), col("b", DType::Utf8)],
    );
    let b = spec_to_batch(&s, &p).unwrap();
    assert_eq!(ints(&b, 0), vec![Some(1), None, Some(3)]);
    assert_eq!(strings(&b, 1), vec!["x", "y", "z"]);

    // Without it the spacers are records of nulls, which `count(*)` counts.
    let without = spec(
        delim(';', RaggedPolicy::PadNulls),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("a", DType::Int64)],
    );
    assert_eq!(spec_to_batch(&without, &p).unwrap().num_rows(), 5);
}

/// The TOML spelling is `op = "remove_empty"`, with no options.
#[test]
fn remove_empty_is_spelled_as_an_op_with_no_options() {
    let t: Transform = toml::from_str("op = \"remove_empty\"").unwrap();
    assert!(matches!(t, Transform::RemoveEmpty {}));
    assert!(toml::from_str::<Transform>("op = \"remove_empty\"\ncolumns = [\"a\"]").is_err());
}

/// Before a framing transform it would change what that transform counts —
/// a `skip_rows` head of 3 would skip three *non-empty* rows — so `validate`
/// refuses it there and says where it belongs.
#[test]
fn remove_empty_before_framing_is_refused_with_where_to_put_it() {
    for framing in [
        Transform::PromoteHeader { rows: 1, join: " ".into() },
        Transform::SkipRows { head: 1, tail: 0 },
        Transform::Transpose {},
    ] {
        let s = spec(
            delim(';', RaggedPolicy::PadNulls),
            vec![Transform::RemoveEmpty {}, framing],
            vec![col("a", DType::Utf8)],
        );
        let errs = s.validate().unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("remove_empty") && e.contains("after")),
            "{errs:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// year_pivot
// ---------------------------------------------------------------------------

fn yy_col(pivot: Option<u8>) -> ColumnSpec {
    let mut c = col("d", DType::Date { format: "%d.%m.%y".into() });
    c.parse.year_pivot = pivot;
    c
}

/// `year_pivot = 30` reads `29` as 2029 and `30` as 1930; unset keeps
/// chrono's window, under which both are 20xx.
#[test]
fn a_year_pivot_decides_the_century_of_a_two_digit_year() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "y.csv", "d\n01.02.29\n01.02.30\n");
    let head = vec![Transform::PromoteHeader { rows: 1, join: " ".into() }];
    let read = |pivot| {
        let b = spec_to_batch(&spec(delim(',', RaggedPolicy::PadNulls), head.clone(), vec![yy_col(pivot)]), &p)
            .unwrap();
        let a = b.column(0).as_any().downcast_ref::<Date32Array>().unwrap();
        (0..a.len()).map(|i| a.value_as_date(i).unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(read(Some(30)), vec!["2029-02-01", "1930-02-01"]);
    assert_eq!(read(None), vec!["2029-02-01", "2030-02-01"]);
}

/// Only on a date or timestamp read with `%y`, and only 0..=100; anything
/// else is refused with a message rather than ignored.
#[test]
fn year_pivot_is_refused_where_it_means_nothing() {
    let refuse = |c: ColumnSpec, needle: &str| {
        let s = spec(delim(',', RaggedPolicy::PadNulls), vec![], vec![c]);
        let errs = s.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("year_pivot") && e.contains(needle)), "{errs:?}");
    };
    let mut four = col("d", DType::Date { format: "%d.%m.%Y".into() });
    four.parse.year_pivot = Some(30);
    refuse(four, "%y");
    let mut text = col("d", DType::Utf8);
    text.parse.year_pivot = Some(30);
    refuse(text, "date");
    refuse(yy_col(Some(101)), "0..=100");
    // 100 is the top: every two-digit year is 20xx.
    assert!(spec(delim(',', RaggedPolicy::PadNulls), vec![], vec![yy_col(Some(100))]).validate().is_ok());
    assert_eq!(
        two_digit_year_note(&yy_col(Some(100))).as_deref(),
        Some("column `d`: two-digit years are read as 2000–2099; set `year_pivot` to change")
    );
    let mut ts = col("t", DType::Timestamp { format: "%d.%m.%y %H:%M".into(), timezone: None });
    ts.parse.year_pivot = Some(30);
    assert!(spec(delim(',', RaggedPolicy::PadNulls), vec![], vec![ts, yy_col(Some(0))]).validate().is_ok());
}

/// When a `%y` format is in force, the note names the window.
#[test]
fn a_two_digit_year_column_names_its_window() {
    assert_eq!(
        two_digit_year_note(&yy_col(None)).as_deref(),
        Some("column `d`: two-digit years are read as 1970–2069; set `year_pivot` to change")
    );
    assert_eq!(
        two_digit_year_note(&yy_col(Some(30))).as_deref(),
        Some("column `d`: two-digit years are read as 1930–2029; set `year_pivot` to change")
    );
    assert_eq!(two_digit_year_note(&col("d", DType::Date { format: "%Y-%m-%d".into() })), None);
}

/// After a column that fills every row — `source_name`, or a constant with a
/// value — no row is empty any more and `remove_empty` would do nothing, in
/// silence. Refused, saying to put it before them. A null-fill constant
/// (`""`) fills nothing, so it does not count.
#[test]
fn remove_empty_after_a_filled_column_is_refused() {
    let head = || Transform::PromoteHeader { rows: 1, join: " ".into() };
    for added in [
        Transform::SourceName { name: "f".into(), from: SourcePart::FileStem, pattern: None },
        Transform::Constant { name: "kanton".into(), value: "CH".into() },
    ] {
        let s = spec(
            delim(';', RaggedPolicy::PadNulls),
            vec![head(), added, Transform::RemoveEmpty {}],
            vec![col("k", DType::Utf8)],
        );
        let errs = s.validate().unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("remove_empty") && e.contains("before")),
            "{errs:?}"
        );
    }
    let null_fill = spec(
        delim(';', RaggedPolicy::PadNulls),
        vec![
            head(),
            Transform::Constant { name: "kanton".into(), value: String::new() },
            Transform::RemoveEmpty {},
        ],
        vec![col("k", DType::Utf8)],
    );
    assert!(null_fill.validate().is_ok());

    // Before them it does its job.
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "k.csv", "k;a\nx;1\n;\ny;3\n");
    let ok = spec(
        delim(';', RaggedPolicy::PadNulls),
        vec![
            head(),
            Transform::RemoveEmpty {},
            Transform::SourceName { name: "f".into(), from: SourcePart::FileStem, pattern: None },
        ],
        vec![col("k", DType::Utf8), col("f", DType::Utf8)],
    );
    assert_eq!(spec_to_batch(&ok, &p).unwrap().num_rows(), 2);
}

/// `transpose` takes no options, and a stray key is refused rather than
/// silently dropped (it used to validate, and `--stamp` rewrote the file
/// without it). The spelling is unchanged.
#[test]
fn transpose_refuses_a_stray_key() {
    let t: Transform = toml::from_str("op = \"transpose\"").unwrap();
    assert!(matches!(t, Transform::Transpose { .. }));
    assert!(toml::from_str::<Transform>("op = \"transpose\"\nrows = 5").is_err());
    assert!(toml::from_str::<Transform>("op = \"transpose\"\ncolumns = [\"a\"]").is_err());
    assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"op":"transpose"}"#);
}

/// A plain type takes no options, and a stray key beside one is refused with
/// serde's own sentence naming it — `type = "utf8"` beside a `format` used to
/// load as `utf8` and drop the format without a word.
#[test]
fn a_plain_type_refuses_a_stray_key() {
    for ty in ["utf8", "bool", "int64", "float64"] {
        for stray in ["format = \"%d.%m.%Y\"", "precision = 3"] {
            let key = stray.split(' ').next().unwrap();
            let e = toml::from_str::<DType>(&format!("type = \"{ty}\"\n{stray}"))
                .expect_err("a stray key beside a plain type was accepted");
            assert!(e.to_string().contains(&format!("unknown field `{key}`")), "{ty}: {e}");
            let e = serde_json::from_str::<DType>(&format!("{{\"type\":\"{ty}\",\"{key}\":1}}"))
                .expect_err("a stray key beside a plain type was accepted (JSON)");
            assert!(e.to_string().contains(&format!("unknown field `{key}`")), "{ty}: {e}");
        }
    }
    // A whole column declaration, as a sidecar carries it.
    let e = toml::from_str::<ColumnSpec>(
        "name = \"d\"\n[dtype]\ntype = \"utf8\"\nformat = \"%d.%m.%Y\"\nprecision = 3",
    )
    .expect_err("a column typed utf8 with a format was accepted");
    assert!(format!("{e}").contains("unknown field `format`"), "{e}");
}

/// Every type still reads what it wrote, in both serialisations.
#[test]
fn every_dtype_round_trips() {
    let all = [
        DType::Utf8,
        DType::Bool,
        DType::Int64,
        DType::Float64,
        DType::Decimal { precision: 14, scale: 2 },
        DType::Date { format: "%d.%m.%Y".into() },
        DType::Timestamp { format: "%Y-%m-%d %H:%M".into(), timezone: Some("+02:00".into()) },
    ];
    for d in all {
        let j = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<DType>(&j).unwrap(), d, "{j}");
        let t = toml::to_string(&d).unwrap();
        assert_eq!(toml::from_str::<DType>(&t).unwrap(), d, "{t}");
    }
    assert_eq!(serde_json::to_string(&DType::Utf8).unwrap(), r#"{"type":"utf8"}"#);
}

// ---------------------------------------------------------------------------
// Spreadsheet serial dates (catalogue E14): `epoch = "excel_days"`, whole
// days since 1899-12-30, a fraction for the time of day.
// ---------------------------------------------------------------------------

fn all_dates(b: &RecordBatch, i: usize) -> Vec<Option<chrono::NaiveDate>> {
    let a = b.column(i).as_any().downcast_ref::<Date32Array>().unwrap();
    (0..a.len()).map(|r| a.value_as_date(r).filter(|_| !a.is_null(r))).collect()
}

/// Ground truth from the spreadsheet itself: 45000 is 2023-03-15, 61 is
/// 1900-03-01 (the first serial past Excel's phantom 1900-02-29).
#[test]
fn excel_days_read_a_serial_as_its_date() {
    let dir = TempDir::new().unwrap();
    let p = dir_file(&dir, "x.csv", "ts,v\n45000,1\n45001,2\n61,3\n2958465,4\n,5\n");
    let s = epoch_spec(Some(EpochUnit::ExcelDays), DType::Date { format: "%s".into() });
    s.validate().unwrap();
    let b = spec_to_batch(&s, &p).unwrap();
    let d = |y, m, dd| Some(chrono::NaiveDate::from_ymd_opt(y, m, dd).unwrap());
    assert_eq!(all_dates(&b, 0), vec![d(2023, 3, 15), d(2023, 3, 16), d(1900, 3, 1), d(9999, 12, 31), None]);
}

/// On a timestamp the fraction is the time of day, read from the digits and
/// rounded to the millisecond (half away from zero), the resolution a
/// spreadsheet keeps: it writes a serial to ~15 significant digits, so 08:00
/// arrives as `45000.3333333333` and read exactly would be 07:59:59.999997.
#[test]
fn excel_days_read_the_fraction_as_the_time_of_day() {
    let dir = TempDir::new().unwrap();
    let ts = DType::Timestamp { format: "%s".into(), timezone: None };
    let at = |h, m, s| {
        chrono::NaiveDate::from_ymd_opt(2023, 3, 15).unwrap().and_hms_opt(h, m, s).unwrap()
    };
    for (written, want) in [
        ("45000.5", at(12, 0, 0)),
        ("45000.3333333333", at(8, 0, 0)),
        ("45000.9999884259", at(23, 59, 59)),
        ("45000.7395833333", at(17, 45, 0)),
    ] {
        let p = dir_file(&dir, "t.csv", &format!("ts,v\n{written},1\n"));
        let b = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), ts.clone()), &p).unwrap();
        assert_eq!(ts_micros(&b, 0), want.and_utc().timestamp_micros(), "{written}");
    }
    // A declared zone says which wall clock the serial was written in.
    let p = dir_file(&dir, "z.csv", "ts,v\n45000.5,1\n");
    let zoned = DType::Timestamp { format: "%s".into(), timezone: Some("+02:00".into()) };
    let b = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), zoned), &p).unwrap();
    assert_eq!(ts_micros(&b, 0), at(12, 0, 0).and_utc().timestamp_micros() - 2 * 3_600_000_000);
}

/// On a DATE the time of day is judged after that rounding: a fraction that
/// rounds to a whole day is that day, any other is refused.
#[test]
fn excel_days_judge_a_date_s_time_of_day_after_rounding() {
    let dir = TempDir::new().unwrap();
    let date = DType::Date { format: "%s".into() };
    let p = dir_file(&dir, "d.csv", "ts,v\n45000.99999999999999,1\n45001.0000000001,2\n");
    let b = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), date.clone()), &p).unwrap();
    let d = |y, m, dd| Some(chrono::NaiveDate::from_ymd_opt(y, m, dd).unwrap());
    assert_eq!(all_dates(&b, 0), vec![d(2023, 3, 16), d(2023, 3, 16)]);
    let p = dir_file(&dir, "h.csv", "ts,v\n45000.5,1\n");
    let e = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), date), &p).expect_err("noon");
    assert!(format!("{e:#}").contains("carries a time of day"), "{e:#}");
}

/// A serial past 9999-12-31 (2958465) is refused naming its row, before any
/// arithmetic: unchecked, a 35-digit serial panicked a debug build and wrapped
/// to 2023-03-14 in a release one.
#[test]
fn excel_days_refuse_a_serial_past_the_last_date() {
    let dir = TempDir::new().unwrap();
    for dtype in [DType::Date { format: "%s".into() }, DType::Timestamp { format: "%s".into(), timezone: None }] {
        for big in ["2958466", "41538374868278621028243970633805767", "1".repeat(60).as_str()] {
            let p = dir_file(&dir, "b.csv", &format!("ts,v\n45000,1\n{big},2\n"));
            let e = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), dtype.clone()), &p)
                .expect_err(big);
            let e = format!("{e:#}");
            assert!(e.contains("row 2") && e.contains("past 9999-12-31"), "{big}: {e}");
        }
    }
}

/// Excel counts a 29 February 1900 that never was, so serials 1–60 name no
/// single date: refused, naming the row. A time of day on a DATE column is
/// refused rather than dropped, and so is anything that is not a serial.
#[test]
fn excel_days_refuse_what_names_no_date() {
    let dir = TempDir::new().unwrap();
    let date = DType::Date { format: "%s".into() };
    for (body, want) in [
        ("ts,v\n45000,1\n59,2\n", "row 2: cannot parse \"59\": \"59\" is spreadsheet serial 59, below 61"),
        ("ts,v\n45000.25,1\n", "carries a time of day"),
        ("ts,v\n-3,1\n", "is not a spreadsheet serial"),
        ("ts,v\n4.5e4,1\n", "is not a spreadsheet serial"),
    ] {
        let p = dir_file(&dir, "r.csv", body);
        let e = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), date.clone()), &p)
            .expect_err(body);
        assert!(format!("{e:#}").contains(want), "{body}: {e:#}");
    }
    let text = epoch_spec(Some(EpochUnit::ExcelDays), DType::Int64);
    let e = format!("{:?}", text.validate().expect_err("a serial is a date, not an integer"));
    assert!(e.contains("`epoch` counts time, which means nothing for a"), "{e}");
    let unit: EpochUnit = serde_json::from_str("\"excel_days\"").unwrap();
    assert_eq!(unit, EpochUnit::ExcelDays);
}

/// A serial written with a declared decimal comma and thousands point goes
/// through the same normalisation a number does: `45.000,5` is noon on
/// 2023-03-15, and a grouping that does not group in threes is refused.
#[test]
fn excel_days_honour_the_declared_separators() {
    let dir = TempDir::new().unwrap();
    let mut c = col("ts", DType::Timestamp { format: "%s".into(), timezone: None });
    c.parse = ValueParsing {
        epoch: Some(EpochUnit::ExcelDays),
        decimal_separator: Some(','),
        thousands_separator: Some('.'),
        ..Default::default()
    };
    let s = spec(
        delim(';', RaggedPolicy::Error),
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![c],
    );
    s.validate().unwrap();
    let p = dir_file(&dir, "s.csv", "ts\n45.000,5\n");
    let b = spec_to_batch(&s, &p).unwrap();
    let noon = chrono::NaiveDate::from_ymd_opt(2023, 3, 15).unwrap().and_hms_opt(12, 0, 0).unwrap();
    assert_eq!(ts_micros(&b, 0), noon.and_utc().timestamp_micros());
    let p = dir_file(&dir, "g.csv", "ts\n4.5000,5\n");
    assert!(spec_to_batch(&s, &p).is_err(), "a thousands point that does not group in threes");
}

/// Rounding the time of day must not carry a serial past the last date: the
/// bound is checked after the carry.
#[test]
fn excel_days_refuse_a_carry_past_the_last_date() {
    let dir = TempDir::new().unwrap();
    for dtype in [DType::Date { format: "%s".into() }, DType::Timestamp { format: "%s".into(), timezone: None }] {
        let p = dir_file(&dir, "c.csv", "ts,v\n2958465.9999999999,1\n");
        let e = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), dtype), &p).expect_err("carried");
        assert!(format!("{e:#}").contains("past 9999-12-31"), "{e:#}");
    }
    let p = dir_file(&dir, "l.csv", "ts,v\n2958465.5,1\n");
    let ts = DType::Timestamp { format: "%s".into(), timezone: None };
    let b = spec_to_batch(&epoch_spec(Some(EpochUnit::ExcelDays), ts), &p).unwrap();
    let noon = chrono::NaiveDate::from_ymd_opt(9999, 12, 31).unwrap().and_hms_opt(12, 0, 0).unwrap();
    assert_eq!(ts_micros(&b, 0), noon.and_utc().timestamp_micros());
}
