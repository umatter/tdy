//! The streaming executor must agree with the materialising one, everywhere.
//!
//! `src/stream.rs` exists to keep peak memory off the size of the file, not
//! to change any answer. So its specification is not a list of cases someone
//! thought of — it is equality with `engine::execute_batches` over every
//! delimited fixture in the tree, including the adversarial ones, and over
//! the transform combinations that are easy to get subtly wrong at a chunk
//! boundary.
//!
//! A failure here means the two paths disagree about what a file says, which
//! is the failure tdy is built to make impossible. There is no "close
//! enough": the batches are compared cell by cell.

use std::path::{Path, PathBuf};

use datafusion::arrow::record_batch::RecordBatch;
use datafusion::arrow::util::pretty::pretty_format_batches;
use tempfile::TempDir;

use tdy::config::Limits;
use tdy::spec::*;
use tdy::{engine, sample, sniff, stream};

/// Every text fixture, whatever its extension: the sweep is only worth
/// something if it actually covers the formats that stream.
fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata")
}

/// Everything a query would see, as text, so a mismatch prints readably.
fn render(batches: &[RecordBatch]) -> String {
    pretty_format_batches(batches).map(|d| d.to_string()).unwrap_or_default()
}

/// Run both executors and require they agree.
fn assert_paths_agree(spec: &ParseSpec, path: &Path, what: &str) {
    assert!(stream::can_stream(spec), "{what}: spec was not streamable");
    let materialised =
        engine::execute_batches(spec, path, Limits::default()).map(|b| render(&b));
    let streamed = stream::execute_batches(spec, path, Limits::default()).map(|b| render(&b));

    match (materialised, streamed) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "{what}: the two paths disagree"),
        (Err(a), Err(b)) => {
            // Both refused. The messages need not be identical, but a file
            // that one path rejects must not be one the other accepts.
            let _ = (a, b);
        }
        (Ok(a), Err(b)) => panic!("{what}: streaming refused a file the engine read:\n{b:#}\n{a}"),
        (Err(a), Ok(b)) => panic!("{what}: streaming read a file the engine refused:\n{a:#}\n{b}"),
    }
}

fn delimited_fixtures() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().map(|n| n == "large" || n == "gen").unwrap_or(false) {
                    continue;
                }
                walk(&p, out);
            } else {
                let ext = p
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if matches!(
                    ext.as_str(),
                    "csv" | "tsv" | "txt" | "dat" | "log" | "ndjson" | "jsonl"
                ) {
                    out.push(p);
                }
            }
        }
    }
    let mut v = Vec::new();
    walk(&testdata(), &mut v);
    v.sort();
    v
}

/// The sweep. Every text fixture, sniffed, then run down both paths —
/// delimited, log lines and fixed-width reports alike.
#[test]
fn both_paths_agree_on_every_delimited_fixture() {
    let files = delimited_fixtures();
    assert!(files.len() > 20, "expected a corpus, found {} files", files.len());

    let mut compared = 0usize;
    for p in &files {
        let Ok(s) = sample::build(p, 64 * 1024, Limits::default()) else { continue };
        let Ok(res) = sniff::sniff(p, &s, Limits::default()) else { continue };
        if !stream::can_stream(&res.spec) {
            continue;
        }
        assert_paths_agree(&res.spec, p, &p.display().to_string());
        compared += 1;
    }
    assert!(
        compared > 20,
        "only {compared} fixtures were actually streamed — the sweep proves little"
    );
    eprintln!("compared {compared} fixtures down both paths");
}

/// The line-oriented sources have to stream too: logs are where the genuinely
/// large files are, and they were the ones still being materialised.
///
/// Their headers come from the extraction — capture-group names — so unlike a
/// delimited file there is no width to discover, and with no `skip_rows` tail
/// they are read exactly once.
#[test]
fn log_fixtures_stream_and_agree() {
    let mut seen = 0usize;
    for p in delimited_fixtures() {
        let Ok(s) = sample::build(&p, 64 * 1024, Limits::default()) else { continue };
        let Ok(res) = sniff::sniff(&p, &s, Limits::default()) else { continue };
        if !matches!(res.spec.extraction, Extraction::Lines { .. }) {
            continue;
        }
        seen += 1;
        assert!(
            stream::can_stream(&res.spec),
            "{}: a `lines` spec was not streamable",
            p.display()
        );
        assert_paths_agree(&res.spec, &p, &p.display().to_string());
    }
    assert!(seen > 0, "no `lines` fixture was exercised");
    eprintln!("compared {seen} log fixtures down both paths");
}

/// Fixed-width, against the committed reports and with the character offsets
/// `testdata/gen/04_logs_fixedwidth.py` documents.
///
/// No fixture sniffs as fixed-width — the decorated reports defeat tier 1, by
/// design and on the record — so the spec is hand-written here, which is how
/// a user would reach this extraction anyway. The UTF-8 and windows-1252
/// reports are the interesting pair: offsets are *character* positions, so an
/// implementation that sliced bytes would truncate "Müller" mid-sequence and
/// slide every later field. Both executors must make the same choice.
#[test]
fn fixed_width_reports_stream_and_agree() {
    let fields: Vec<FixedField> = [
        ("kunde", 0u32, 24u32),
        ("land", 24, 26),
        ("menge", 27, 34),
        ("betrag_chf", 35, 48),
        ("abweichung", 49, 60),
        ("marge_pct", 61, 68),
        ("bemerkung", 69, 9999),
    ]
    .into_iter()
    .map(|(name, start, end)| FixedField { name: name.into(), start, end })
    .collect();

    let mut seen = 0usize;
    for (name, encoding) in [
        ("logs_fixed_width_report_utf8.txt", None),
        ("logs_fixed_width_report_ascii.txt", None),
        ("logs_fixed_width_report_cp1252.txt", Some("windows-1252".to_string())),
    ] {
        let p = testdata().join(name);
        if !p.exists() {
            continue;
        }
        let s = ParseSpec {
            extraction: Extraction::FixedWidth { encoding, fields: fields.clone() },
            transforms: vec![Transform::DropRowsMatching {
                pattern: "^(-+|=+)?$".into(),
                column: None,
            }],
            columns: vec![
                col("kunde", DType::Utf8),
                col("land", DType::Utf8),
                col("bemerkung", DType::Utf8),
            ],
            confidence: Some(1.0),
            notes: vec![],
        };
        assert!(stream::can_stream(&s), "{name}: fixed_width was not streamable");
        assert_paths_agree(&s, &p, name);
        seen += 1;
    }
    assert!(seen > 0, "no fixed-width report fixture was found");
    eprintln!("compared {seen} fixed-width reports down both paths");
}

// ---------------------------------------------------------------------------
// The places a chunked pipeline goes wrong
// ---------------------------------------------------------------------------

fn write(dir: &TempDir, name: &str, body: &str) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, body).unwrap();
    p
}

fn delimited() -> Extraction {
    Extraction::Delimited {
        delimiter: ',',
        quote: Some('"'),
        escape: None,
        encoding: None,
        comment: None,
        ragged: RaggedPolicy::PadNulls,
        region: None,
    }
}

fn spec(transforms: Vec<Transform>, columns: Vec<ColumnSpec>) -> ParseSpec {
    ParseSpec {
        extraction: delimited(),
        transforms,
        columns,
        confidence: Some(1.0),
        notes: vec![],
    }
}

fn col(name: &str, dtype: DType) -> ColumnSpec {
    ColumnSpec {
        name: name.into(),
        source: None,
        dtype,
        nullable: true,
        parse: ValueParsing::default(),
        pointer: None,
    }
}

/// A gzip member of `region,betrag\nZH,10\n` (mtime 0) — the trailer is a
/// real CRC32 and ISIZE, so gunzip would accept it.
const GZ: &[u8] = &[
    31, 139, 8, 0, 0, 0, 0, 0, 2, 3, 43, 74, 77, 207, 204, 207, 211, 73, 74, 45, 41, 74, 76, 231,
    138, 242, 208, 49, 52, 224, 2, 0, 129, 245, 9, 214, 20, 0, 0, 0,
];

/// A spec a hand-written sidecar could carry for a compressed file that was
/// never sniffed: `encoding = "utf-8"` is what sends the streaming executor
/// down its raw-bytes opener, which never touches the engine's decoder.
fn utf8_spec() -> ParseSpec {
    let mut s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("region", DType::Utf8), col("betrag", DType::Int64)],
    );
    s.extraction = Extraction::Delimited {
        delimiter: ',',
        quote: Some('"'),
        escape: None,
        encoding: Some("utf-8".into()),
        comment: None,
        ragged: RaggedPolicy::PadNulls,
        region: None,
    };
    s
}

/// Both executors read a compressed file as its contents — the streaming
/// path's own opener materialises it exactly as the engine's readers do —
/// and agree, even when a hand-written sidecar says `utf-8`.
#[test]
fn both_executors_read_a_compressed_file_and_agree() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("x.csv");
    std::fs::write(&p, GZ).unwrap();
    let spec = utf8_spec();
    let a = render(&engine::execute_batches(&spec, &p, Limits::default()).unwrap());
    let b = render(&stream::execute_batches(&spec, &p, Limits::default()).unwrap());
    assert_eq!(a, b);
    assert!(a.contains("ZH") && a.contains("10"), "{a}");
    assert_paths_agree(&spec, &p, "gzip bytes named .csv");
}

/// The same, end to end: a frozen query over a stamped sidecar, on both
/// executors, returns the one row the archive holds.
#[test]
fn a_frozen_query_over_a_compressed_file_reads_it_on_both_executors() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("x.csv");
    std::fs::write(&p, GZ).unwrap();
    tdy::sidecar::save(
        &p,
        &utf8_spec(),
        tdy::sidecar::ProvenanceInfo {
            method: tdy::spec::InferenceMethod::Manual,
            model: None,
            prompt_version: None,
            sampled_bytes: None,
        },
    )
    .unwrap();
    let sql = format!("select count(*) from messy('{}')", p.display());
    for env in [&[][..], &[("TDY_NO_STREAM", "1")][..]] {
        let out = tdy_env(&["query", "--frozen", &sql], env);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "env {env:?}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("| 1 "), "env {env:?}: {text}");
    }
}

/// `fill_down` carries a value from one row to the next. Across a batch
/// boundary the carry has to survive, and a chunked implementation that
/// starts each batch with an empty carry loses exactly one value per
/// 65,536 rows — a corruption rare enough to survive any small test.
#[test]
fn fill_down_carries_across_a_batch_boundary() {
    let dir = TempDir::new().unwrap();
    let mut body = String::from("grp,val\n");
    // Well past BATCH_ROWS, with the group named once and never again.
    body.push_str("Ost,1\n");
    for i in 2..70_000 {
        body.push_str(&format!(",{i}\n"));
    }
    let p = write(&dir, "carry.csv", &body);

    let s = spec(
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::FillDown { columns: vec!["grp".into()], direction: Default::default() },
        ],
        vec![col("grp", DType::Utf8), col("val", DType::Int64)],
    );
    assert_paths_agree(&s, &p, "fill_down across a batch boundary");

    // And say what the right answer actually is, not just that both agree.
    let batches = stream::execute_batches(&s, &p, Limits::default()).unwrap();
    assert!(batches.len() > 1, "test did not span more than one batch");
    let text = render(&batches);
    assert!(!text.contains("|  |"), "a blank group survived the fill");
}

/// A `skip_rows` tail is the end of the file, which a streaming reader has
/// not seen yet when it starts. Dropping the wrong rows here would silently
/// delete data or keep a total in.
#[test]
fn a_skip_rows_tail_drops_the_end_not_the_middle() {
    let dir = TempDir::new().unwrap();
    let mut body = String::from("Report\nk,v\n");
    for i in 1..1000 {
        body.push_str(&format!("r{i},{i}\n"));
    }
    body.push_str("Total,999999\n");
    let p = write(&dir, "tail.csv", &body);

    let s = spec(
        vec![
            Transform::SkipRows { head: 1, tail: 1 },
            Transform::PromoteHeader { rows: 1, join: " ".into() },
        ],
        vec![col("k", DType::Utf8), col("v", DType::Int64)],
    );
    assert_paths_agree(&s, &p, "skip_rows tail");

    let text = render(&stream::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(!text.contains("999999"), "the Total row survived");
    assert!(text.contains("r999"), "the last real row was dropped instead");
}

/// `unpivot` turns one input row into several output rows, so input and
/// output row counts diverge and the batch boundary must follow the output.
#[test]
fn unpivot_expands_rows_without_losing_any_at_a_boundary() {
    let dir = TempDir::new().unwrap();
    let mut body = String::from("region,jan,feb\n");
    for i in 0..40_000 {
        body.push_str(&format!("r{i},{i},{}\n", i + 1));
    }
    let p = write(&dir, "wide.csv", &body);

    let s = spec(
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::Unpivot {
                id_columns: vec!["region".into()],
                value_columns: vec!["jan".into(), "feb".into()],
                variable_name: "monat".into(),
                value_name: "betrag".into(),
                levels: Vec::new(),
            },
        ],
        vec![
            col("region", DType::Utf8),
            col("monat", DType::Utf8),
            col("betrag", DType::Int64),
        ],
    );
    assert_paths_agree(&s, &p, "unpivot across a batch boundary");

    let batches = stream::execute_batches(&s, &p, Limits::default()).unwrap();
    let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
    assert_eq!(rows, 80_000, "unpivot lost or duplicated rows");
}

/// A row dropped by `drop_rows_matching` must not take the fill_down carry
/// with it: the value has to reach the row *after* the dropped one, across
/// the gap the drop leaves.
#[test]
fn a_dropped_row_does_not_break_the_fill_down_carry() {
    let dir = TempDir::new().unwrap();
    let body = "grp,val\nOst,1\nZwischensumme,99\n,2\n,3\n";
    let p = write(&dir, "drop.csv", body);

    // Drop first, then fill: the subtotal row is gone before the carry runs,
    // so "Ost" reaches the rows beneath it.
    let s = spec(
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::DropRowsMatching {
                pattern: "^Zwischensumme$".into(),
                column: Some("grp".into()),
            },
            Transform::FillDown { columns: vec!["grp".into()], direction: Default::default() },
        ],
        vec![col("grp", DType::Utf8), col("val", DType::Int64)],
    );
    assert_paths_agree(&s, &p, "drop before fill_down");

    let text = render(&stream::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(!text.contains("99"), "the subtotal row survived");
    assert_eq!(text.matches("Ost").count(), 3, "the carry did not reach past the drop");
}

/// Transform order is not cosmetic, and the streaming driver must honour the
/// order the spec gives rather than a convenient fixed one.
///
/// The same two transforms in the two orders mean different things: filling
/// first propagates the subtotal's own label into the blank rows beneath it,
/// so the drop then matches those too and takes three rows instead of one.
/// That is a real footgun in spec authoring; what matters here is that both
/// executors fall into it identically.
#[test]
fn fill_then_drop_and_drop_then_fill_are_different_and_both_paths_know_it() {
    let dir = TempDir::new().unwrap();
    let body = "grp,val\nOst,1\nZwischensumme,99\n,2\n,3\n";
    let p = write(&dir, "order.csv", body);

    let fill = Transform::FillDown { columns: vec!["grp".into()], direction: Default::default() };
    let drop = Transform::DropRowsMatching {
        pattern: "^Zwischensumme$".into(),
        column: Some("grp".into()),
    };
    let head = Transform::PromoteHeader { rows: 1, join: " ".into() };
    let cols = || vec![col("grp", DType::Utf8), col("val", DType::Int64)];

    let fill_first = spec(vec![head.clone(), fill.clone(), drop.clone()], cols());
    let drop_first = spec(vec![head, drop, fill], cols());
    assert_paths_agree(&fill_first, &p, "fill then drop");
    assert_paths_agree(&drop_first, &p, "drop then fill");

    let a = render(&stream::execute_batches(&fill_first, &p, Limits::default()).unwrap());
    let b = render(&stream::execute_batches(&drop_first, &p, Limits::default()).unwrap());
    assert_ne!(a, b, "the two orders produced the same table — order was ignored");
    assert_eq!(a.matches("Ost").count(), 1, "fill-then-drop should keep only Ost");
    assert_eq!(b.matches("Ost").count(), 3, "drop-then-fill should carry Ost down");
}

/// An empty file still has to produce a schema, or a query over it fails
/// with a shape error instead of returning no rows.
#[test]
fn a_header_only_file_still_produces_one_empty_batch() {
    let dir = TempDir::new().unwrap();
    let p = write(&dir, "empty.csv", "k,v\n");
    let s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("k", DType::Utf8), col("v", DType::Int64)],
    );
    assert_paths_agree(&s, &p, "header-only file");
    let batches = stream::execute_batches(&s, &p, Limits::default()).unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].num_rows(), 0);
    assert_eq!(batches[0].num_columns(), 2);
}

/// A ragged file under `ragged = "error"` must be refused by both paths, and
/// the streaming one must still name the offending row rather than shrugging.
#[test]
fn a_ragged_file_is_refused_with_the_offending_row() {
    let dir = TempDir::new().unwrap();
    let p = write(&dir, "ragged.csv", "k,v\na,1\nb,2,3\nc,3\n");
    let s = ParseSpec {
        extraction: Extraction::Delimited {
            delimiter: ',',
            quote: Some('"'),
            escape: None,
            encoding: None,
            comment: None,
            ragged: RaggedPolicy::Error,
            region: None,
        },
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![col("k", DType::Utf8), col("v", DType::Int64)],
        confidence: Some(1.0),
        notes: vec![],
    };
    let err = stream::execute_batches(&s, &p, Limits::default())
        .expect_err("a ragged file was accepted under ragged = error");
    let msg = format!("{err:#}");
    assert!(msg.contains("row 3"), "error does not name the offending row: {msg}");
    assert!(msg.contains("3 field"), "error does not give the arity: {msg}");
}

/// The cell limit has to apply on this path too, and before the work is done.
#[test]
fn the_cell_limit_still_applies_when_streaming() {
    let dir = TempDir::new().unwrap();
    let mut body = String::from("k,v\n");
    for i in 0..1000 {
        body.push_str(&format!("r{i},{i}\n"));
    }
    let p = write(&dir, "limited.csv", &body);
    let s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("k", DType::Utf8), col("v", DType::Int64)],
    );
    let tight = Limits { max_streamed_cells: 100, ..Limits::default() };
    let err = stream::execute_batches(&s, &p, tight).expect_err("the cell limit did not apply");
    assert!(format!("{err:#}").contains("max_streamed_cells"), "{err:#}");
}

/// The streaming limit must also bite on a source that needs no measuring
/// pass — a log with no `skip_rows` tail is read exactly once, so a check
/// that lived only in the counting pass would never run.
#[test]
fn the_streaming_limit_applies_to_a_source_with_no_counting_pass() {
    let dir = TempDir::new().unwrap();
    let mut body = String::new();
    for i in 0..500 {
        body.push_str(&format!("2026-02-10 03:14:0{} INFO thing happened n={i}\n", i % 10));
    }
    let p = write(&dir, "app.log", &body);
    let s = ParseSpec {
        extraction: Extraction::Lines {
            pattern: r"^(?P<ts>\S+ \S+) (?P<level>\w+) (?P<msg>.*)$".into(),
            encoding: None,
            on_no_match: NoMatchPolicy::Skip,
        },
        transforms: vec![],
        columns: vec![col("level", DType::Utf8)],
        confidence: Some(1.0),
        notes: vec![],
    };
    // No tail and a header from the pattern: nothing counted this in advance.
    assert!(stream::can_stream(&s));
    let tight = Limits { max_streamed_cells: 30, ..Limits::default() };
    let err = stream::execute_batches(&s, &p, tight)
        .expect_err("the streaming limit did not apply without a counting pass");
    assert!(format!("{err:#}").contains("max_streamed_cells"), "{err:#}");
}

/// Specs the streaming driver does not implement must be *declined*, not
/// mis-executed — the caller falls back to the materialising path.
#[test]
fn unstreamable_shapes_are_declined_rather_than_guessed() {
    // A JSON document has to be parsed whole before its records exist.
    let json = ParseSpec {
        extraction: Extraction::Json { lines: false, pointer: None, record: false },
        transforms: vec![],
        columns: vec![],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert!(!stream::can_stream(&json));

    // Excel is materialised by its reader whatever we do.
    let excel = ParseSpec {
        extraction: Extraction::Excel { sheet_name: None, sheet_index: None, range: None, region_ordinal: None },
        transforms: vec![],
        columns: vec![],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert!(!stream::can_stream(&excel));

    // skip_rows after promote_header addresses a different set of rows than
    // the driver's prologue assumes.
    let late_skip = spec(
        vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SkipRows { head: 1, tail: 0 },
        ],
        vec![],
    );
    assert!(!stream::can_stream(&late_skip));

    // A transform after unpivot addresses the rewritten header.
    let after_unpivot = spec(
        vec![
            Transform::Unpivot {
                id_columns: vec!["a".into()],
                value_columns: vec!["b".into()],
                variable_name: "k".into(),
                value_name: "v".into(),
                levels: Vec::new(),
            },
            Transform::FillDown { columns: vec!["a".into()], direction: Default::default() },
        ],
        vec![],
    );
    assert!(!stream::can_stream(&after_unpivot));

    // A line-oriented source already has a header; promoting one over it
    // replaces it with data rows, which the driver does not implement.
    let promote_over_lines = ParseSpec {
        extraction: Extraction::Lines {
            pattern: "(?P<a>.+)".into(),
            encoding: None,
            on_no_match: NoMatchPolicy::Skip,
        },
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert!(!stream::can_stream(&promote_over_lines));
}

// ---------------------------------------------------------------------------
// The lazy table provider
// ---------------------------------------------------------------------------
//
// Above a size threshold `messy()` returns a StreamingTable rather than a
// MemTable: the file is re-read on each scan and no batch outlives its
// consumer, so peak memory follows the batch rather than the file. These run
// with TDY_LAZY_ABOVE_BYTES=0, which forces every streamable file down that
// path without needing a 64 MB fixture.

fn tdy_env(args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_tdy"));
    c.args(args);
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().expect("run tdy")
}

fn sample_file(dir: &TempDir) -> PathBuf {
    let mut body = String::from("region,menge\n");
    for i in 0..5000 {
        body.push_str(&format!("{},{i}\n", ["Ost", "West"][i % 2]));
    }
    write(dir, "lazy.csv", &body)
}

/// The lazy provider must answer exactly what the cached one answers.
#[test]
fn the_lazy_provider_gives_the_same_answers_as_the_cached_one() {
    let dir = TempDir::new().unwrap();
    let p = sample_file(&dir);
    let sql = format!(
        "SELECT region, count(*) n, sum(menge) s FROM messy('{}') GROUP BY region ORDER BY region",
        p.display()
    );

    let eager = tdy_env(&["query", &sql], &[("TDY_LAZY_ABOVE_BYTES", "999999999")]);
    let lazy = tdy_env(&["query", &sql], &[("TDY_LAZY_ABOVE_BYTES", "0")]);
    assert!(eager.status.success(), "{}", String::from_utf8_lossy(&eager.stderr));
    assert!(lazy.status.success(), "{}", String::from_utf8_lossy(&lazy.stderr));
    assert_eq!(
        String::from_utf8_lossy(&eager.stdout),
        String::from_utf8_lossy(&lazy.stdout),
        "the lazy provider disagreed with the cached one"
    );
}

/// Row order has to survive being produced by a background task: `--frozen`
/// promising "same file, same answer" is worth nothing if a scan can reorder.
#[test]
fn the_lazy_provider_keeps_file_order() {
    let dir = TempDir::new().unwrap();
    let p = sample_file(&dir);
    let sql = format!("SELECT menge FROM messy('{}')", p.display());
    let first = tdy_env(&["query", &sql], &[("TDY_LAZY_ABOVE_BYTES", "0")]);
    assert!(first.status.success());
    for _ in 0..3 {
        let again = tdy_env(&["query", &sql], &[("TDY_LAZY_ABOVE_BYTES", "0")]);
        assert_eq!(first.stdout, again.stdout, "the lazy scan reordered rows between runs");
    }
    let eager = tdy_env(&["query", &sql], &[("TDY_LAZY_ABOVE_BYTES", "999999999")]);
    assert_eq!(first.stdout, eager.stdout, "lazy and cached disagreed on row order");
}

/// The failure that would be worst: a parse error raised inside the producer
/// task, after some batches have already been handed over. If it were
/// swallowed, the query would return the rows read so far and look like a
/// short file — a silently wrong answer, which is the one thing tdy must not
/// do. It has to fail loudly instead.
#[test]
fn an_error_after_the_first_batch_fails_the_query_rather_than_truncating() {
    let dir = TempDir::new().unwrap();
    // Well over one batch, with an unparseable integer far into the file.
    let mut body = String::from("k,v\n");
    for i in 0..70_000 {
        body.push_str(&format!("r{i},{i}\n"));
    }
    body.push_str("bad,not-a-number\n");
    let p = write(&dir, "late_error.csv", &body);

    // A spec that insists v is an integer, so the bad row is fatal.
    let s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("k", DType::Utf8), col("v", DType::Int64)],
    );
    let sidecar = p.with_file_name("late_error.csv.tdy.toml");
    std::fs::write(
        &sidecar,
        toml::to_string(&serde_json::json!({
            "spec_version": 1,
            "source": { "path": "late_error.csv", "blake3": "0", "bytes": 0 },
            "provenance": {
                "method": "manual",
                "tool_version": "0.1.0",
                "created_at": "2026-01-01T00:00:00Z"
            },
            "spec": serde_json::to_value(&s).unwrap(),
        }))
        .unwrap(),
    )
    .unwrap();
    let stamp = tdy_env(&["validate", p.to_str().unwrap(), "--stamp"], &[]);
    assert!(
        stamp.status.success(),
        "could not stamp the hand-written spec: {}",
        String::from_utf8_lossy(&stamp.stderr)
    );

    let out = tdy_env(
        &["query", &format!("SELECT count(*) FROM messy('{}')", p.display())],
        &[("TDY_LAZY_ABOVE_BYTES", "0")],
    );
    assert!(
        !out.status.success(),
        "a mid-file parse error was swallowed; the query returned:\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("not-a-number") || err.contains("row"),
        "the error does not say what went wrong:\n{err}"
    );
}

/// A LIMIT closes the receiver early. The producer must notice and stop
/// rather than block forever on a full channel or report a spurious failure.
#[test]
fn a_limit_stops_the_producer_without_an_error() {
    let dir = TempDir::new().unwrap();
    let mut body = String::from("k,v\n");
    for i in 0..200_000 {
        body.push_str(&format!("r{i},{i}\n"));
    }
    let p = write(&dir, "limited_scan.csv", &body);
    let out = tdy_env(
        &["query", &format!("SELECT k FROM messy('{}') LIMIT 3", p.display())],
        &[("TDY_LAZY_ABOVE_BYTES", "0")],
    );
    assert!(
        out.status.success(),
        "a LIMIT over the lazy provider failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("r0"), "no rows came back:\n{text}");
    assert!(!text.contains("r100"), "LIMIT was not applied:\n{text}");
}

/// A batch is bounded by cells, not rows, because a row is as wide as the
/// file. 65,536 rows of a 1,000-column file is 65 million strings — a 134 MB
/// fixture measured at 4.2 GB before this was fixed, since width was the one
/// dimension nothing bounded.
///
/// Memory cannot be asserted from inside a test, so what is pinned here is
/// the mechanism: a wide file must come back in many small batches rather
/// than a few enormous ones, and must still say exactly what a narrow file
/// says.
#[test]
fn a_wide_file_is_cut_into_batches_by_cells_not_rows() {
    let dir = TempDir::new().unwrap();
    const COLS: usize = 512;
    const ROWS: usize = 9_000;
    let mut body = (0..COLS).map(|i| format!("c{i}")).collect::<Vec<_>>().join(",");
    body.push('\n');
    let row = vec!["7"; COLS].join(",");
    for _ in 0..ROWS {
        body.push_str(&row);
        body.push('\n');
    }
    let p = write(&dir, "wide.csv", &body);

    let s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("c0", DType::Int64), col("c511", DType::Int64)],
    );
    let batches = stream::execute_batches(&s, &p, Limits::default()).unwrap();

    let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
    assert_eq!(rows, ROWS, "rows were lost or duplicated");

    // 9,000 rows is well under BATCH_ROWS, so a row-bounded implementation
    // would return exactly one batch holding 4.6M cells.
    assert!(
        batches.len() > 1,
        "a {COLS}-column file came back in one batch — the bound is still on rows"
    );
    let widest = batches.iter().map(|b| b.num_rows()).max().unwrap_or(0);
    assert!(
        widest * COLS <= 1 << 21,
        "a batch held {} cells, far past the cell bound",
        widest * COLS
    );

    // And the values are still right.
    assert_paths_agree(&s, &p, "a wide file");
}

/// NDJSON is the last format that streams, and the one with the most
/// semantics to get wrong: the header is the union of every record's keys in
/// first-seen order, a missing key is an empty value (not a shifted row), and
/// a file mixing objects with scalars has no tabular reading and is refused.
///
/// None of that is knowable from a prefix, which is why discovery is a real
/// pass over the file rather than a guess from the first few records — a
/// column that only appears late must not vanish.
#[test]
fn ndjson_streams_with_the_same_semantics_as_the_materialising_path() {
    let mut seen = 0usize;
    for p in delimited_fixtures() {
        let ext = p.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        if ext != "ndjson" && ext != "jsonl" {
            continue;
        }
        let Ok(s) = sample::build(&p, 64 * 1024, Limits::default()) else { continue };
        let Ok(res) = sniff::sniff(&p, &s, Limits::default()) else { continue };
        if !matches!(res.spec.extraction, Extraction::Json { lines: true, .. }) {
            continue;
        }
        seen += 1;
        assert!(
            stream::can_stream(&res.spec),
            "{}: an NDJSON spec was not streamable",
            p.display()
        );
        assert_paths_agree(&res.spec, &p, &p.display().to_string());
    }
    assert!(seen >= 3, "only {seen} NDJSON fixtures were exercised");
    eprintln!("compared {seen} NDJSON fixtures down both paths");
}

/// A key that appears only in a late record must still become a column, and
/// records without it must get an empty value rather than a shifted row.
#[test]
fn a_late_ndjson_key_still_becomes_a_column() {
    let dir = TempDir::new().unwrap();
    let mut body = String::new();
    for i in 0..5000 {
        body.push_str(&format!("{{\"a\":{i},\"b\":\"x\"}}\n"));
    }
    body.push_str("{\"a\":9999,\"b\":\"y\",\"late\":\"here\"}\n");
    let p = write(&dir, "late_key.ndjson", &body);

    let s = ParseSpec {
        extraction: Extraction::Json { lines: true, pointer: None, record: false },
        transforms: vec![],
        columns: vec![
            col("a", DType::Int64),
            col("b", DType::Utf8),
            col("late", DType::Utf8),
        ],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert!(stream::can_stream(&s));
    assert_paths_agree(&s, &p, "a late NDJSON key");

    let text = render(&stream::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(text.contains("here"), "the late key's value was lost:\n{text}");
}

/// A number serde_json could not hold exactly keeps the digits the file wrote,
/// identically on both executors: a 25-digit integer and a 30-digit decimal,
/// beside ordinary numbers that must read exactly as they always have.
#[test]
fn a_numbers_digits_survive_on_both_executors() {
    let dir = TempDir::new().unwrap();
    let mut body = String::new();
    for i in 0..3 {
        body.push_str(&format!(
            "{{\"id\":123456789012345678901234{i},\"amount\":0.12345678901234567890123456789{i},\"n\":1.0,\"k\":1e3}}\n"
        ));
    }
    let p = write(&dir, "big.ndjson", &body);
    let s = ParseSpec {
        extraction: Extraction::Json { lines: true, pointer: None, record: false },
        transforms: vec![],
        columns: vec![col("id", DType::Utf8), col("amount", DType::Utf8), col("n", DType::Utf8), col("k", DType::Utf8)],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert_paths_agree(&s, &p, "long numbers");
    let text = render(&stream::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(text.contains("| 1234567890123456789012340 | 0.123456789012345678901234567890 | 1.0 | 1000.0 |"), "{text}");
}

/// A JSON *array* is one document: no record exists until it is parsed whole,
/// so it must be declined rather than streamed badly. Same for a pointer,
/// which only applies to the array form.
#[test]
fn a_json_array_is_not_streamed() {
    let array = ParseSpec {
        extraction: Extraction::Json { lines: false, pointer: None, record: false },
        transforms: vec![],
        columns: vec![],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert!(!stream::can_stream(&array));

    let pointed = ParseSpec {
        extraction: Extraction::Json { lines: true, pointer: Some("/data".into()), record: false },
        transforms: vec![],
        columns: vec![],
        confidence: Some(1.0),
        notes: vec![],
    };
    assert!(!stream::can_stream(&pointed));
}

/// A region is a row window applied before anything else, identically by
/// both executors; a window past the end is an error naming the file's
/// length, never an empty table.
#[test]
fn a_row_window_selects_a_block_on_both_executors() {
    let dir = TempDir::new().unwrap();
    let body = "Datum;Region;Betrag\n28.01.2025;Ost;190.00\n28.02.2025;West;200.00\n\nDatum;Region;Betrag\n28.04.2025;Ost;490.00\n28.05.2025;West;500.00\n28.06.2025;Nord;510.00\n";
    let p = write(&dir, "two.csv", body);
    // The fixture's header text is title-cased ("Region", "Betrag"); column
    // resolution is case-sensitive (confirmed general behaviour, unrelated
    // to `region`), so the columns must match the file's own spelling.
    let mut s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("Region", DType::Utf8), col("Betrag", DType::Decimal { precision: 14, scale: 2 })],
    );
    s.extraction = Extraction::Delimited {
        delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None,
        ragged: RaggedPolicy::PadNulls, region: Some(RowWindow { start: 4, end: 8, ordinal: 1 }),
    };
    let a = render(&engine::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(a.contains("Nord") && a.contains("510.00") && !a.contains("190.00"), "{a}");
    assert_eq!(a.matches("2025").count(), 0, "the date column is projected away; only the block's rows: {a}");
    assert_paths_agree(&s, &p, "row window");

    let mut past = s.clone();
    if let Extraction::Delimited { region, .. } = &mut past.extraction { *region = Some(RowWindow { start: 40, end: 50, ordinal: 1 }); }
    let e = format!("{:#}", engine::execute_batches(&past, &p, Limits::default()).unwrap_err());
    assert!(e.contains("past the end") && e.contains("8 rows"), "{e}");
}

/// `read_text` caps a preview/dry-run read to a 4 MiB prefix whenever
/// `max_rows` is set, regardless of how generous that row cap is. A window
/// declared deep in a bigger-than-4-MiB file is real — the uncapped
/// executor finds it — but a capped read never reaches it, and that must
/// read as "the sample didn't get far enough", not "there is no such row".
#[test]
fn a_region_past_a_capped_sample_is_truncated_not_past_the_end() {
    let dir = TempDir::new().unwrap();
    // 200,001 rows, each `id,padding` — long enough that the file is well
    // over 4 MiB (`PREVIEW_BYTES`) and row 150,000 sits well past the 4 MiB
    // mark, so a capped read never reaches the window below.
    let pad = "x".repeat(30);
    let mut body = String::with_capacity(7_500_000);
    for i in 0..200_001u32 {
        body.push_str(&i.to_string());
        body.push(',');
        body.push_str(&pad);
        body.push('\n');
    }
    assert!(body.len() as u64 > 4 * 1024 * 1024, "fixture must exceed the preview cap");
    let p = write(&dir, "big.csv", &body);

    let mut s = spec(vec![], vec![col("col_1", DType::Int64)]);
    s.extraction = Extraction::Delimited {
        delimiter: ',', quote: Some('"'), escape: None, encoding: None, comment: None,
        ragged: RaggedPolicy::PadNulls, region: Some(RowWindow { start: 150_000, end: 150_005, ordinal: 1 }),
    };

    // A real, in-bounds window: the uncapped executor (both paths) reads it.
    let rendered = render(&engine::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(rendered.contains("150000") && rendered.contains("150004"), "{rendered}");
    assert_paths_agree(&s, &p, "a region past a capped sample");

    // A dry run/preview caps the read well short of row 150,000 on this
    // file, so the window's own rows never appear in the sample: the same
    // spec, unchanged, must still come back Ok (an empty, truncated read),
    // not the spurious "past the end" refusal.
    engine::dry_run(&s, &p, Limits::default())
        .expect("a region past the capped sample must read as truncated, not as an error");

    // A window that starts past the file's *real* end (200,001 rows) is
    // still refused, naming the true row count — this read is uncapped, so
    // the file's whole length is known and the refusal is not spurious.
    let mut past = s.clone();
    if let Extraction::Delimited { region, .. } = &mut past.extraction {
        *region = Some(RowWindow { start: 300_000, end: 300_005, ordinal: 1 });
    }
    let e = format!("{:#}", engine::execute_batches(&past, &p, Limits::default()).unwrap_err());
    assert!(e.contains("past the end") && e.contains("200001 rows"), "{e}");
}

/// A window counts *physical* lines — a record's own quoted newlines
/// included — because that is what `regions_of` counted when it named the
/// block. Both executors used to subtract embedded newlines from the index,
/// so a quoted `"Ost\nNord"` in block 1 shifted block 2's window up by one
/// and swallowed its header (or, with the shift the other way, a
/// neighbour's rows).
#[test]
fn a_quoted_newline_does_not_shift_the_next_blocks_window() {
    let dir = TempDir::new().unwrap();
    // Physical lines: 0 header, 1-2 one record with an embedded newline,
    // 3 a plain record, 4 blank, 5 header, 6-8 rows. `regions_of` splits at
    // line 4, so block 2 is {5, 9}.
    let body = "Datum;Region;Betrag\n28.01.2025;\"Ost\nNord\";190.00\n28.02.2025;West;200.00\n\nDatum;Region;Betrag\n28.04.2025;Ost;490.00\n28.05.2025;West;500.00\n28.06.2025;Nord;510.00\n";
    let p = write(&dir, "quoted.csv", body);
    let w = tdy::engine::regions_of(&p, None, Limits::default()).unwrap();
    assert_eq!(
        w.windows,
        [RowWindow { start: 0, end: 4, ordinal: 1 }, RowWindow { start: 5, end: 9, ordinal: 2 }],
        "the split counts physical lines"
    );

    let mut s = spec(
        vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("Region", DType::Utf8), col("Betrag", DType::Decimal { precision: 14, scale: 2 })],
    );
    for (w, want, absent) in [
        (RowWindow { start: 5, end: 9, ordinal: 2 }, "510.00", "190.00"),
        (RowWindow { start: 0, end: 4, ordinal: 1 }, "190.00", "510.00"),
    ] {
        s.extraction = Extraction::Delimited {
            delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None,
            ragged: RaggedPolicy::PadNulls, region: Some(w),
        };
        let a = render(&engine::execute_batches(&s, &p, Limits::default()).unwrap());
        assert!(a.contains(want) && !a.contains(absent), "block {}: {a}", w.ordinal);
        assert_paths_agree(&s, &p, "a quoted newline before the window");
    }
    // Block 2's own sum, on both executors: 490 + 500 + 510.
    s.extraction = Extraction::Delimited {
        delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None,
        ragged: RaggedPolicy::PadNulls,
        region: Some(RowWindow { start: 5, end: 9, ordinal: 2 }),
    };
    let a = render(&engine::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(a.contains("490.00") && a.contains("500.00") && a.contains("510.00"), "{a}");
    assert_eq!(a.matches("2025").count(), 0, "block 2's header was promoted, not read as data: {a}");
}

/// A window that names only blank lines *inside* the file is empty, not
/// past the end. The materialising executor says so (its refusal is
/// `raw_index <= start` after a complete read, and the index ran past the
/// window); the streaming one refused on "the counting pass produced no
/// rows", which is also true of an empty block. Same file, same spec, two
/// different answers is the disagreement the streaming sweep exists to
/// prevent.
#[test]
fn a_window_on_blank_lines_inside_the_file_is_empty_on_both_executors() {
    let dir = TempDir::new().unwrap();
    let body = "Datum;Region;Betrag\n28.01.2025;Ost;190.00\n28.02.2025;West;200.00\n\n\nDatum;Region;Betrag\n28.04.2025;Ost;490.00\n";
    let p = write(&dir, "gap.csv", body);
    let mut s = spec(vec![], vec![col("col_1", DType::Utf8)]);
    s.extraction = Extraction::Delimited {
        delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None,
        ragged: RaggedPolicy::PadNulls, region: Some(RowWindow { start: 3, end: 5, ordinal: 1 }),
    };
    let a = engine::execute_batches(&s, &p, Limits::default())
        .map(|b| render(&b))
        .map_err(|e| format!("{e:#}"));
    let b = stream::execute_batches(&s, &p, Limits::default())
        .map(|b| render(&b))
        .map_err(|e| format!("{e:#}"));
    // Both refuse, and for the same reason: the block is empty, so the
    // declared column has nothing to come from. (The two spell DataFusion's
    // projection failure slightly differently — that is general to the two
    // paths and what `assert_paths_agree` already tolerates; what must not
    // differ is *why* the file was refused.)
    for (which, r) in [("engine", &a), ("stream", &b)] {
        let msg = r.as_ref().expect_err("an empty block cannot supply a column");
        assert!(msg.contains("col_1"), "{which}: {msg}");
        assert!(
            !msg.contains("past the end"),
            "{which}: the window is inside the file; it is empty, not missing: {msg}"
        );
    }
}

/// The width a delimited table is rectangularised to is measured over the
/// rows `skip_rows` keeps, as `engine` measures it after the skip. A title
/// line wider than the table, skipped, used to widen the streamed table by
/// phantom columns (`col_3`, `col_4`) the engine never had — a query naming
/// one read nulls on one executor and failed on the other.
#[test]
fn a_skipped_title_wider_than_the_table_adds_no_columns() {
    let dir = TempDir::new().unwrap();
    let p = write(
        &dir,
        "title.csv",
        "Bericht Q1, Zuerich, final, v2\n\nDatum,Betrag\n2025-01-01,10\n2025-01-02,11\n2025-01-03,12\n",
    );
    let skip_then_header = vec![
        Transform::SkipRows { head: 1, tail: 0 },
        Transform::PromoteHeader { rows: 1, join: " ".into() },
    ];
    let named = spec(skip_then_header.clone(), vec![col("Datum", DType::Utf8), col("Betrag", DType::Int64)]);
    assert_paths_agree(&named, &p, "title.csv, the table's own columns");
    let phantom = spec(skip_then_header.clone(), vec![col("Datum", DType::Utf8), col("col_3", DType::Utf8)]);
    assert_paths_agree(&phantom, &p, "title.csv, a column only a wide title would make");

    // A footer as wide, cut by the tail, is not measured either.
    let p = write(&dir, "footer.csv", "Datum,Betrag\n2025-01-01,10\n2025-01-02,11\nSumme, alle, Regionen, 21\n");
    let tail = spec(
        vec![Transform::SkipRows { head: 0, tail: 1 }, Transform::PromoteHeader { rows: 1, join: " ".into() }],
        vec![col("Datum", DType::Utf8), col("col_4", DType::Utf8)],
    );
    assert_paths_agree(&tail, &p, "footer.csv, a column only a wide footer would make");

    // And `ragged = "error"` judges the rows that are left, on both paths.
    let mut strict = named;
    if let Extraction::Delimited { ragged, .. } = &mut strict.extraction {
        *ragged = RaggedPolicy::Error;
    }
    let p = dir.path().join("title.csv");
    assert_paths_agree(&strict, &p, "title.csv under ragged = error");
    assert!(stream::execute_batches(&strict, &p, Limits::default()).is_ok(), "the skipped title is not a ragged row");
}

/// `remove_empty` is a row-local op in spec order on both executors, and
/// its order against `fill_down` means something: filling first puts the
/// label into the spacer row, which then has a value and survives as a
/// record with no amount; removing first drops the spacer before the carry
/// could reach it.
#[test]
fn remove_empty_streams_and_its_order_against_fill_down_is_kept() {
    let dir = TempDir::new().unwrap();
    let p = write(&dir, "spacers.csv", "grp,val\nOst,1\n,\n,2\n,,\nWest,3\n , \n");

    let head = Transform::PromoteHeader { rows: 1, join: " ".into() };
    let fill = Transform::FillDown { columns: vec!["grp".into()], direction: Default::default() };
    let cols = || vec![col("grp", DType::Utf8), col("val", DType::Int64)];

    let alone = spec(vec![head.clone(), Transform::RemoveEmpty {}], cols());
    assert_paths_agree(&alone, &p, "remove_empty alone");
    let text = render(&stream::execute_batches(&alone, &p, Limits::default()).unwrap());
    assert_eq!(text.lines().count(), 4 + 3, "three records survive:\n{text}");

    let fill_first = spec(vec![head.clone(), fill.clone(), Transform::RemoveEmpty {}], cols());
    let remove_first = spec(vec![head, Transform::RemoveEmpty {}, fill], cols());
    assert_paths_agree(&fill_first, &p, "fill then remove_empty");
    assert_paths_agree(&remove_first, &p, "remove_empty then fill");

    let a = render(&stream::execute_batches(&fill_first, &p, Limits::default()).unwrap());
    let b = render(&stream::execute_batches(&remove_first, &p, Limits::default()).unwrap());
    assert_eq!(a.matches("Ost").count(), 4, "fill-then-remove keeps the filled spacers:\n{a}");
    assert_eq!(a.matches("West").count(), 2, "{a}");
    assert_eq!(b.matches("Ost").count(), 2, "remove-then-fill drops them first:\n{b}");
    assert_eq!(b.matches("West").count(), 1, "{b}");
}

/// A body transform sees rows after the ragged policy on both executors.
///
/// With no `promote_header` nothing had rectangularised the engine's table
/// before `remove_empty` or a whole-row `drop_rows_matching` ran, so it tested
/// `;;5` while the streaming reader, which applies the policy as it reads,
/// tested the truncated `;`: `count(*)` was 3 against 2. Both now see the
/// row the policy leaves, under every policy.
#[test]
fn a_headerless_ragged_file_gives_body_transforms_the_same_rows_on_both_executors() {
    let dir = TempDir::new().unwrap();
    let p = write(&dir, "rag.csv", "1;2\n;;5\n3;4\n;\n");
    let with = |ragged, t: Transform| {
        let mut s = spec(vec![t], vec![col("col_1", DType::Int64), col("col_2", DType::Int64)]);
        s.extraction = Extraction::Delimited {
            delimiter: ';',
            quote: Some('"'),
            escape: None,
            encoding: None,
            comment: None,
            ragged,
            region: None,
        };
        s
    };
    let drop5 = || Transform::DropRowsMatching { pattern: "5".into(), column: None };
    let rows = |s: &ParseSpec| -> Vec<usize> {
        let e: usize = engine::execute_batches(s, &p, Limits::default())
            .unwrap()
            .iter()
            .map(|b| b.num_rows())
            .sum();
        let st: usize = stream::execute_batches(s, &p, Limits::default())
            .unwrap()
            .iter()
            .map(|b| b.num_rows())
            .sum();
        vec![e, st]
    };
    for (ragged, removed, dropped) in
        [(RaggedPolicy::TruncateExtra, 2, 4), (RaggedPolicy::PadNulls, 3, 3)]
    {
        let r = with(ragged, Transform::RemoveEmpty {});
        assert_paths_agree(&r, &p, "remove_empty, headerless ragged");
        assert_eq!(rows(&r), vec![removed, removed], "remove_empty under {ragged:?}");
        let d = with(ragged, drop5());
        assert_paths_agree(&d, &p, "drop_rows_matching, headerless ragged");
        assert_eq!(rows(&d), vec![dropped, dropped], "drop_rows_matching under {ragged:?}");
    }
    for t in [Transform::RemoveEmpty {}, drop5()] {
        let s = with(RaggedPolicy::Error, t);
        assert!(engine::execute_batches(&s, &p, Limits::default()).is_err());
        assert!(stream::execute_batches(&s, &p, Limits::default()).is_err());
    }
}

/// `year_pivot` is applied by the one parse function both executors call.
#[test]
fn a_year_pivot_reads_the_same_on_both_executors() {
    let dir = TempDir::new().unwrap();
    let p = write(&dir, "yy.csv", "d\n01.02.29\n01.02.30\n31.12.99\n");
    let mut c = col("d", DType::Date { format: "%d.%m.%y".into() });
    c.parse.year_pivot = Some(30);
    let s = spec(vec![Transform::PromoteHeader { rows: 1, join: " ".into() }], vec![c]);
    assert_paths_agree(&s, &p, "year_pivot");
    let text = render(&stream::execute_batches(&s, &p, Limits::default()).unwrap());
    assert!(text.contains("1930-02-01") && text.contains("2029-02-01") && text.contains("1999-12-31"), "{text}");
}

/// A spec naming a generated column past the modal width under `ragged =
/// "truncate_extra"` is refused by both executors with one sentence, and the
/// sentence names the policy that cut the rows — not `quote`, which is the
/// cure only when two reads of the file disagreed about its width.
#[test]
fn a_column_past_a_truncated_width_names_the_ragged_policy_on_both_paths() {
    let dir = TempDir::new().unwrap();
    let p = write(&dir, "trunc.csv", "#;#;#\n#;#;#\n#;#;#\na;1;2;3\nb;4;5;6\n");
    let s = ParseSpec {
        extraction: Extraction::Delimited {
            delimiter: ';',
            quote: Some('"'),
            escape: None,
            encoding: None,
            comment: None,
            ragged: RaggedPolicy::TruncateExtra,
            region: None,
        },
        transforms: vec![Transform::DropRowsMatching { pattern: "^#".into(), column: None }],
        columns: (1..=4).map(|i| col(&format!("col_{i}"), DType::Utf8)).collect(),
        confidence: Some(1.0),
        notes: vec![],
    };
    let want = "resolving output column `col_4`: the spec names `col_4`, but under \
                `ragged = \"truncate_extra\"` rows wider than this file's modal width of 3 \
                column(s) are truncated to it, so the spec names a column beyond it; \
                `ragged = \"pad_nulls\"` keeps the wider rows";
    let engine = engine::execute_batches(&s, &p, Limits::default())
        .expect_err("the engine read a column that truncation removed");
    let streamed = stream::execute_batches(&s, &p, Limits::default())
        .expect_err("the stream read a column that truncation removed");
    assert_eq!(format!("{engine:#}"), want);
    assert_eq!(format!("{streamed:#}"), want);
}

/// Spreadsheet serials read identically on both executors: the date, the
/// time of day from the fraction, and the refusal below serial 61.
#[test]
fn excel_days_agree_on_both_paths() {
    let dir = TempDir::new().unwrap();
    let mut ts = col("ts", DType::Timestamp { format: "%s".into(), timezone: None });
    ts.parse.epoch = Some(EpochUnit::ExcelDays);
    let mut d = col("d", DType::Date { format: "%s".into() });
    d.parse.epoch = Some(EpochUnit::ExcelDays);
    let s = spec(vec![Transform::PromoteHeader { rows: 1, join: " ".into() }], vec![ts, d]);
    let p = write(&dir, "x.csv", "ts,d\n45000.5,45000\n45001.75,45001\n61,61\n,\n");
    assert_paths_agree(&s, &p, "excel_days");
    let bad = write(&dir, "bad.csv", "ts,d\n45000.5,45000\n45001.75,60\n");
    assert_paths_agree(&s, &bad, "excel_days below 61");
    let e = stream::execute_batches(&s, &bad, Limits::default()).expect_err("serial 60");
    assert!(format!("{e:#}").contains("\"60\" is spreadsheet serial 60, below 61"), "{e:#}");
}
