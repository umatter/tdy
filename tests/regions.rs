use datafusion::arrow::array::{Array, StringArray};
use std::path::{Path, PathBuf};
use tdy::config::Limits;
use tdy::spec::RowWindow;

fn fixture(name: &str) -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join(name) }
fn tdy_in(dir: &Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_tdy")).args(args).current_dir(dir).env("TDY_BACKEND", "none").output().unwrap()
}
fn tdy(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_tdy")).args(args).env("TDY_BACKEND", "none").output().unwrap()
}

#[test]
fn stacked_blocks_are_found_at_blank_rows_in_file_order() {
    let w = tdy::engine::regions_of(&fixture("regions_three.csv"), None, Limits::default()).unwrap();
    assert_eq!(w.windows, [RowWindow { start: 0, end: 4, ordinal: 1 }, RowWindow { start: 5, end: 9, ordinal: 2 }, RowWindow { start: 10, end: 14, ordinal: 3 }]);
    assert!(w.dropped.is_empty(), "nothing was discarded: {w:?}");
    let w = tdy::engine::regions_of(&fixture("regions_three.xlsx"), Some("Data"), Limits::default()).unwrap();
    assert_eq!(w.windows.len(), 3);
    assert!(tdy::engine::regions_of(&fixture("compressed_plain.csv"), None, Limits::default()).unwrap().windows.is_empty(), "one block is no region");
    // A title block above one table: the split finds one proper block, not two,
    // and says the banner is two lines nothing reads.
    let w = tdy::engine::regions_of(&fixture("regions_titled.csv"), None, Limits::default()).unwrap();
    assert_eq!(w.windows, [RowWindow { start: 3, end: 7, ordinal: 1 }]);
    assert_eq!(w.dropped, [tdy::engine::DroppedRun { start: 0, end: 2, width: 1, widest: 1, last_width: 1 }]);
    assert_eq!(w.block_width, 3);
    assert_eq!(w.table_shaped().count(), 0, "a 1-field banner is not a table");
    // The same file with a 3-field run below the minimum: the run is dropped
    // and it IS table-shaped, so a person has to rule on it.
    let w = tdy::engine::regions_of(&fixture("regions_short_block.csv"), None, Limits::default()).unwrap();
    assert_eq!(w.windows, [RowWindow { start: 3, end: 7, ordinal: 1 }]);
    assert_eq!(w.dropped, [tdy::engine::DroppedRun { start: 0, end: 2, width: 3, widest: 3, last_width: 3 }]);
    assert_eq!(w.table_shaped().count(), 1);
}

/// "One block spanning the whole file" means the file has exactly one
/// non-blank run at all — a leading or trailing blank line is padding, not
/// a second region, even though the sole run then no longer starts at line
/// 0 or end at the last line.
#[test]
fn leading_or_trailing_blank_lines_are_padding_not_a_region() {
    let dir = tempfile::TempDir::new().unwrap();
    for (name, content) in [("leading.csv", "\n\na\nb\nc\nd\n"), ("trailing.csv", "a\nb\nc\nd\n\n")] {
        let p = dir.path().join(name);
        std::fs::write(&p, content).unwrap();
        let w = tdy::engine::regions_of(&p, None, Limits::default()).unwrap();
        assert!(w.windows.is_empty(), "{name}: expected no regions, got {w:?}");
    }
}

/// A lock naming three regions of one file, written by hand with
/// hand-written region sidecars, reads as three members with each block's
/// own sum — pinning `regions_three.csv`'s block-3 ground truth (900.00) by
/// a test rather than only a generator docstring.
#[test]
fn a_hand_written_lock_over_three_regions_reads_all_and_names_them() {
    use tdy::lockfile::{Lock, Member, LOCK_VERSION};
    use tdy::spec::{ColumnSpec, DType, Extraction, InferenceMethod, ParseSpec, RaggedPolicy, Transform, ValueParsing};
    let dir = tempfile::TempDir::new().unwrap();
    let f = dir.path().join("report.csv");
    std::fs::copy(fixture("regions_three.csv"), &f).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (month DATE NOT NULL, region TEXT NOT NULL, amount DECIMAL(14,2) NOT NULL) WITH (files = '*.csv', date_order = 'dmy', provenance = 'true');").unwrap();
    let target = tdy::target::Target::load(&t).unwrap();
    let col = |name: &str, source: &str, dtype: DType| ColumnSpec { name: name.into(), source: Some(source.into()), dtype, nullable: false, parse: ValueParsing::default(), pointer: None };
    let spec = |w: RowWindow| ParseSpec {
        extraction: Extraction::Delimited { delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None, ragged: RaggedPolicy::PadNulls, region: Some(w) },
        transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
        columns: vec![col("month", "Datum", DType::Date { format: "%d.%m.%Y".into() }), col("region", "Region", DType::Utf8), col("amount", "Betrag", DType::Decimal { precision: 14, scale: 2 })],
        confidence: Some(1.0), notes: vec![],
    };
    let prov = || tdy::sidecar::ProvenanceInfo { method: InferenceMethod::Manual, model: None, prompt_version: None, sampled_bytes: None };
    tdy::sidecar::save_member(&f, None, Some(1), &spec(RowWindow { start: 0, end: 4, ordinal: 1 }), prov()).unwrap();
    tdy::sidecar::save_member(&f, None, Some(2), &spec(RowWindow { start: 5, end: 9, ordinal: 2 }), prov()).unwrap();
    tdy::sidecar::save_member(&f, None, Some(3), &spec(RowWindow { start: 10, end: 14, ordinal: 3 }), prov()).unwrap();
    let (blake3, bytes) = tdy::sidecar::hash_file(&f).unwrap();
    let member = |n: u32| Member { path: "report.csv".into(), sheet: None, region: Some(n), blake3: blake3.clone(), bytes, spec_digest: tdy::lockfile::spec_digest_for(&f, None, Some(n)), review: None, accepted: false, spec: None, notes: Vec::new(), plan_check: None };
    Lock { lock_version: LOCK_VERSION, target: "q".into(), target_hash: tdy::lockfile::target_hash(&target), tool_version: "test".into(), created_at: "now".into(), specs: Vec::new(), members: vec![member(1), member(2), member(3)] }.save(&t).unwrap();
    let out = tdy(&["query", &format!("SELECT _member, sum(amount) AS total FROM dataset('{}') GROUP BY 1 ORDER BY 1", t.display())]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("report.csv#1") && text.contains("600.00"), "{text}");
    assert!(text.contains("report.csv#2") && text.contains("1500.00"), "{text}");
    assert!(text.contains("report.csv#3") && text.contains("900.00"), "{text}");
}

fn three_pile() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three.csv"), dir.path().join("report.csv")).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files = '*.csv', date_order = 'dmy', provenance = 'true');").unwrap();
    (dir, t)
}

/// Three stacked tables become three members, every one waiting on a person,
/// accepted by name one at a time; the acceptance survives a refit.
#[test]
fn stacked_tables_become_region_members_that_wait_on_a_person() {
    let (dir, t) = three_pile();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    for n in 1..=3 { assert!(text.contains(&format!("report.csv#{n}")), "{text}"); }
    // `render_pile_text` prints "REVIEW" twice per unaccepted member — once
    // as the status word, once as the "REVIEW: <reason>" detail line — the
    // same established format `tests/dataset.rs`'s single-member review
    // assertions check with `.contains`, so three members is six, not three.
    assert_eq!(text.matches("REVIEW").count(), 6, "{text}");
    assert!(text.contains("split at blank rows"), "{text}");
    let sql = format!("SELECT _member, sum(amount) AS total FROM dataset('{}') GROUP BY 1 ORDER BY 1", t.display());
    let out = tdy(&["query", &sql]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("report.csv#1"));
    for n in 1..=3 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("report.csv#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("600.00") && text.contains("1500.00") && text.contains("900.00"), "{text}");
    let out = tdy(&["fit", t.to_str().unwrap()]);
    assert!(out.status.success());
    let lock = std::fs::read_to_string(dir.path().join("q.tdy.lock")).unwrap();
    assert_eq!(lock.matches("accepted = true").count(), 3, "{lock}");
    assert_eq!(lock.matches("region = ").count(), 3, "{lock}");
    assert!(dir.path().join("report.csv#2.tdy.toml").exists() && !dir.path().join("report.csv.tdy.toml").exists());
}

/// A block of a different kind is never merged into the table above it,
/// and never dropped in silence either. It fails the gates, so it is not a
/// member: the table is the one block that passes — a plain member reading
/// only its own rows. But the recap has two fields on a row, which is data,
/// not a banner, so whether those lines belong to the dataset is a person's
/// call: the member waits, `dataset()` refuses it, and after `--accept` it
/// reads the table's 600.00 alone.
#[test]
fn a_summary_block_is_not_merged_and_waits_on_a_person() {
    let (dir, t) = three_pile();
    std::fs::copy(fixture("regions_summary.csv"), dir.path().join("report.csv")).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("report.csv#"), "the recap is not a member: {text}");
    assert!(text.contains("REVIEW: a run of 4 line(s) at lines 6–9 was not read"), "{text}");
    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    assert!(!out.status.success(), "unaccepted: {}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stderr).contains("report.csv"), "{}", String::from_utf8_lossy(&out.stderr));
    let out = tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q = query(&t, "SELECT count(*) AS n, sum(amount) AS total FROM DS");
    assert!(q.contains("| 3 | 600.00 |"), "block 1 alone: {q}");
}

/// A title block above one table is one plain member with a note and no review.
#[test]
fn one_block_under_a_title_is_a_plain_member_without_review() {
    let (dir, t) = three_pile();
    std::fs::copy(fixture("regions_titled.csv"), dir.path().join("report.csv")).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("REVIEW") && !text.contains("#1"), "{text}");
    let sc = std::fs::read_to_string(dir.path().join("report.csv.tdy.toml")).unwrap();
    assert!(sc.contains("[spec.extraction.region]") || sc.contains("region = {"), "the window is in the plain sidecar: {sc}");
}

/// The sheet form: a block on a sheet of a workbook. A one-sheet workbook is
/// not a *sheet* member (discovery asks regions of the plain unit, whose
/// sheet is the workbook's only sheet), so the expected name is
/// `book.xlsx#2`, not `book.xlsx#Data#2` — only a sheet that was itself
/// expanded into a member gets `#Sheet#N`.
#[test]
fn stacked_tables_on_a_sheet_become_sheet_region_members() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files = '*.xlsx', date_order = 'dmy');").unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("book.xlsx#2"), "{text}");
    assert!(dir.path().join("book.xlsx#2.tdy.toml").exists());
}

#[test]
fn a_region_member_can_be_excluded_by_reference() {
    let (dir, t) = three_pile();
    let ddl = std::fs::read_to_string(&t).unwrap().replace("files = '*.csv',", "files = '*.csv', exclude = 'report.csv#3',");
    std::fs::write(&t, ddl).unwrap();
    for n in 1..=2 { tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("report.csv#{n}")]); }
    let lock = std::fs::read_to_string(dir.path().join("q.tdy.lock")).unwrap();
    assert!(lock.contains("region = 2") && !lock.contains("region = 3"), "{lock}");
}

/// The used range does not always start at the sheet's own A1. `regions_of`
/// returns windows relative to the used range, so turning a window into an
/// A1 address has to add the range's own `start()` back in — otherwise the
/// read still succeeds, just against the wrong sheet rows and columns
/// (blank margin, or a neighbouring block), which is exactly the silent
/// wrong-value failure this project refuses.
#[test]
fn a_sheet_region_is_addressed_from_the_used_ranges_own_origin() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three_offset.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files = '*.xlsx', date_order = 'dmy', provenance = 'true');").unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    for n in 1..=3 { assert!(text.contains(&format!("book.xlsx#{n}")), "{text}"); }
    for n in 1..=3 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("book.xlsx#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let sql = format!("SELECT _member, sum(amount) AS total FROM dataset('{}') GROUP BY 1 ORDER BY 1", t.display());
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("600.00") && text.contains("1500.00") && text.contains("900.00"), "{text}");
}

/// A `source_name` column reading `from = "region"` holds the block's own
/// 1-based ordinal, in every row — the same fact `#N` names the member by,
/// now readable as data rather than only as a member name.
#[test]
fn source_name_from_region_puts_the_ordinal_in_a_column() {
    use tdy::spec::{ColumnSpec, DType, SourcePart, Transform, ValueParsing};
    let (dir, t) = three_pile();
    for n in 1..=3 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("report.csv#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let f = dir.path().join("report.csv");
    let mut spec = match tdy::sidecar::load_member(&f, None, Some(2)).unwrap() {
        tdy::sidecar::SidecarStatus::Fresh(sc) => sc.spec,
        other => panic!("expected a fresh region-2 sidecar: {other:?}"),
    };
    spec.transforms.push(Transform::SourceName {
        name: "block".into(),
        from: SourcePart::Region,
        pattern: None,
    });
    spec.columns.push(ColumnSpec {
        name: "block".into(),
        source: None,
        dtype: DType::Utf8,
        nullable: false,
        parse: ValueParsing::default(),
        pointer: None,
    });
    let batches = tdy::engine::execute_batches(&spec, &f, Limits::default()).unwrap();
    let mut rows_seen = 0usize;
    for b in &batches {
        let idx = b.schema().index_of("block").unwrap();
        let col = b.column(idx).as_any().downcast_ref::<StringArray>().unwrap();
        for i in 0..col.len() {
            assert_eq!(col.value(i), "2", "every row of region 2 must read \"2\"");
            rows_seen += 1;
        }
    }
    assert!(rows_seen > 0, "expected at least one row");
}

/// The same transform on a plain (whole-file) spec has no region to read —
/// this must fail loudly naming `from = "region"`, not silently emit an
/// empty or wrong column.
#[test]
fn source_name_from_region_fails_without_a_region() {
    use tdy::spec::{ColumnSpec, DType, Extraction, RaggedPolicy, SourcePart, Transform, ValueParsing};
    let dir = tempfile::TempDir::new().unwrap();
    let f = dir.path().join("plain.csv");
    std::fs::write(&f, "a\n1\n2\n").unwrap();
    let spec = tdy::spec::ParseSpec {
        extraction: Extraction::Delimited {
            delimiter: ',',
            quote: None,
            escape: None,
            encoding: None,
            comment: None,
            ragged: RaggedPolicy::PadNulls,
            region: None,
        },
        transforms: vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            Transform::SourceName { name: "block".into(), from: SourcePart::Region, pattern: None },
        ],
        columns: vec![
            ColumnSpec { name: "a".into(), source: None, dtype: DType::Utf8, nullable: true, parse: ValueParsing::default(), pointer: None },
            ColumnSpec { name: "block".into(), source: None, dtype: DType::Utf8, nullable: false, parse: ValueParsing::default(), pointer: None },
        ],
        confidence: Some(1.0),
        notes: vec![],
    };
    let err = format!("{:#}", tdy::engine::execute_batches(&spec, &f, Limits::default()).unwrap_err());
    assert!(err.contains("from = \"region\""), "{err}");
}

/// `regions_of` must stream a text file rather than materialise it — a
/// blank-row split runs on every plain member on every `tdy fit`, including
/// the sidecar-reuse fast path, so an O(file) read there would turn a
/// cheap freshness check into an expensive one. This proves the streaming
/// path's *correctness* on a large file (one block, no blank line, of
/// ~50 MB: still no regions) without a size assumption baked into the
/// assertion — cargo's test harness has no practical way to assert a peak-
/// RSS bound from inside the process being measured.
///
/// Ignored by default (building the fixture is real I/O on every run).
/// To confirm the *memory* claim by hand — that peak RSS stays flat and
/// does not track the file's ~50 MB — build the test binary and measure it
/// directly, not through `cargo test` (which would measure cargo's own
/// process):
///
/// ```text
/// cargo test --release --test regions --no-run
/// BIN=$(find target/release/deps -maxdepth 1 -name 'regions-*' -type f -executable | head -1)
/// /usr/bin/time -f "wall %es peak_rss %MkB" "$BIN" --ignored --exact \
///   regions_of_streams_a_large_file
/// ```
///
/// Compare the reported `peak_rss` against the same command run on a
/// `~5 MB` fixture (shrink `TARGET_BYTES` below) — a streaming split's
/// peak RSS should not move with the file size; the old whole-file
/// `read_text` path would show it growing roughly linearly.
#[test]
#[ignore]
fn regions_of_streams_a_large_file() {
    use std::io::Write;
    const TARGET_BYTES: usize = 50 * 1024 * 1024;
    let dir = tempfile::TempDir::new().unwrap();
    let p = dir.path().join("big.csv");
    let mut f = std::fs::File::create(&p).unwrap();
    writeln!(f, "a,b,c").unwrap();
    let row = "1,2,3\n";
    let rows = TARGET_BYTES / row.len();
    for _ in 0..rows {
        f.write_all(row.as_bytes()).unwrap();
    }
    drop(f);
    let w = tdy::engine::regions_of(&p, None, Limits::default()).unwrap();
    assert!(w.windows.is_empty(), "one block, no blank line anywhere, is no region: {w:?}");
}

/// A run the split discarded is data nothing reads. `regions_short_block.csv`
/// holds 1600.00 across two runs; the 2-line one is below the 3-row minimum,
/// so the window covers only the 1500.00 block. Reading that window and
/// reporting `fits` would answer 1500.00 for a file that holds 1600.00 —
/// quieter than the loud refusal the same file gets with no window at all.
/// So: the dropped run is named in the member's note and printed by the CLI,
/// and — because its first line is 3 fields wide exactly like the kept
/// block's — it waits on a person.
#[test]
fn a_dropped_run_that_looks_like_a_table_is_named_and_waits_on_a_person() {
    let (dir, t) = three_pile();
    std::fs::copy(fixture("regions_short_block.csv"), dir.path().join("report.csv")).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("REVIEW"), "a discarded table-shaped run waits on a person: {text}");
    assert!(text.contains("lines 1–2"), "the note names the lines nothing read: {text}");
    assert!(text.contains("not read"), "{text}");

    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    assert!(!out.status.success(), "unaccepted: {}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stderr).contains("report.csv"), "{}", String::from_utf8_lossy(&out.stderr));

    let out = tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("1500.00") && !text.contains("1600.00"), "the kept block's sum only: {text}");
}

/// A title banner is not table-shaped: one field where the block's header
/// has three. `regions_titled.csv` stays a plain, unreviewed member, and
/// the banner is still named as lines nothing read.
#[test]
fn a_dropped_run_that_is_not_table_shaped_asks_nothing() {
    let (dir, t) = three_pile();
    std::fs::copy(fixture("regions_titled.csv"), dir.path().join("report.csv")).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("REVIEW"), "a 1-field banner is not a table: {text}");
    assert!(text.contains("lines 1–2") && text.contains("not read"), "{text}");
    let _ = dir;
}

/// Fit the three-block pile and accept every member, so the lock is written
/// and the dataset queries. Returns the directory and the target.
fn three_pile_accepted() -> (tempfile::TempDir, PathBuf) {
    let (dir, t) = three_pile();
    for n in 1..=3 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("report.csv#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    (dir, t)
}

/// Rewrite one region sidecar's window in place, leaving everything else —
/// including `source.region` — exactly as `tdy fit` wrote it.
fn edit_window(dir: &Path, member: &str, start: u64, end: u64, ordinal: u32) {
    let p = dir.join(format!("{member}.tdy.toml"));
    let text = std::fs::read_to_string(&p).unwrap();
    let (before, rest) = text.split_once("[spec.extraction.region]").expect("a region window");
    let tail = rest.splitn(4, '\n').nth(4).unwrap_or("");
    let rest_after = rest
        .match_indices('\n')
        .nth(3)
        .map(|(i, _)| &rest[i + 1..])
        .unwrap_or(tail);
    std::fs::write(
        &p,
        format!("{before}[spec.extraction.region]\nstart = {start}\nend = {end}\nordinal = {ordinal}\n{rest_after}"),
    )
    .unwrap();
}

/// C2, part one: the ordinal a region sidecar's own window carries has to
/// agree with the region it is the sidecar *for*. `report.csv#2.tdy.toml`
/// whose window says ordinal 1 is a spec for some other block filed under
/// this member's name, and reading it would total block 1 twice.
#[test]
fn a_region_sidecar_whose_window_names_another_ordinal_is_refused() {
    let (dir, t) = three_pile_accepted();
    edit_window(dir.path(), "report.csv#2", 0, 4, 1);
    let f = dir.path().join("report.csv");
    let err = tdy::sidecar::load_member(&f, None, Some(2)).expect_err("the ordinals disagree");
    let msg = format!("{err:#}");
    assert!(msg.contains("report.csv#2"), "{msg}");
    assert!(msg.contains("ordinal"), "{msg}");

    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("2100.00"), "block 1 must never be read twice: {text}");
    assert!(!out.status.success(), "{text}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("report.csv#2"), "{}", String::from_utf8_lossy(&out.stderr));
}

/// C2, part two: a hand-edited window that still names its own ordinal
/// passes every check the sidecar can make on its own — only the split
/// knows the block really starts at line 5. `tdy fit` must not reuse a spec
/// that reads a different block from the one this member is, or three
/// members read two blocks and the pile totals 2100.00 where the file
/// holds 3000.00.
#[test]
fn a_region_sidecar_whose_window_is_not_the_blocks_is_a_contradiction() {
    let (dir, t) = three_pile_accepted();
    edit_window(dir.path(), "report.csv#2", 0, 4, 2);
    // A person's spec says so: `method = "manual"`. A tool-written one whose
    // window disagrees is re-planned instead (see the renumbering tests).
    let sc = dir.path().join("report.csv#2.tdy.toml");
    let text = std::fs::read_to_string(&sc).unwrap().replace("method = \"heuristic\"", "method = \"manual\"");
    std::fs::write(&sc, text).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("report.csv#2") && text.contains("CONTRADICTS"), "{text}");
    assert!(text.contains("lines 6–9"), "the block's own lines are named, 1-based: {text}");

    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("2100.00"), "block 1 must never be read twice: {text}");
    assert!(!out.status.success(), "{text}");
}

/// The single-file tools take a member reference and find its sidecar
/// through `sidecar::resolve_ref`. `report.csv#2.tdy.toml` is the sidecar
/// path of the sheet reading *and* of the region reading, so a fallback
/// that only asked whether the file existed saw two candidates and refused
/// every region member by name. A sidecar declares which member it is
/// about; one file cannot declare two.
#[test]
fn validate_and_check_can_name_a_region_member() {
    let (dir, t) = three_pile_accepted();
    let cwd = dir.path();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_tdy"))
            .args(args)
            .current_dir(cwd)
            .env("TDY_BACKEND", "none")
            .output()
            .unwrap()
    };
    let out = run(&["validate", "report.csv#2"]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("could mean"), "one member, one reading: {text}");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("region 2") || text.contains("#2"), "{text}");

    let out = run(&["check", t.to_str().unwrap(), "--against", "report.csv#2"]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("could mean"), "one member, one reading: {text}");
    assert!(out.status.success(), "{text}");
}

/// CRLF line endings: `\r` is ASCII whitespace, so a `\r\n`-only line is
/// blank to the splitter and a `\r\n` terminator is one line, exactly as a
/// bare `\n` is. Two stacked blocks land on {0,4} and {5,9}, and both
/// executors read each block's own sum from them — this pins the behaviour
/// rather than leaving it to the reader of `is_ascii_whitespace`.
#[test]
fn a_crlf_file_splits_on_the_same_windows_and_both_executors_agree() {
    use tdy::spec::{ColumnSpec, DType, Extraction, ParseSpec, RaggedPolicy, Transform, ValueParsing};
    let dir = tempfile::TempDir::new().unwrap();
    let p = dir.path().join("crlf.csv");
    let body = [
        "Datum;Region;Betrag",
        "05.01.2025;Ost;190.00",
        "12.01.2025;West;200.00",
        "19.01.2025;Nord;210.00",
        "",
        "Datum;Region;Betrag",
        "05.02.2025;Ost;490.00",
        "12.02.2025;West;500.00",
        "19.02.2025;Nord;510.00",
    ]
    .join("\r\n")
        + "\r\n";
    std::fs::write(&p, &body).unwrap();
    let r = tdy::engine::regions_of(&p, None, Limits::default()).unwrap();
    assert_eq!(
        r.windows,
        [RowWindow { start: 0, end: 4, ordinal: 1 }, RowWindow { start: 5, end: 9, ordinal: 2 }]
    );
    assert!(r.dropped.is_empty(), "{r:?}");

    for (w, want) in [(r.windows[0], "190.00"), (r.windows[1], "490.00")] {
        let spec = ParseSpec {
            extraction: Extraction::Delimited {
                delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None,
                ragged: RaggedPolicy::PadNulls, region: Some(w),
            },
            transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
            columns: vec![ColumnSpec {
                name: "Betrag".into(), source: None, dtype: DType::Decimal { precision: 14, scale: 2 },
                nullable: false, parse: ValueParsing::default(), pointer: None,
            }],
            confidence: Some(1.0),
            notes: vec![],
        };
        let render = |bs: &[datafusion::arrow::array::RecordBatch]| {
            datafusion::arrow::util::pretty::pretty_format_batches(bs).unwrap().to_string()
        };
        let a = render(&tdy::engine::execute_batches(&spec, &p, Limits::default()).unwrap());
        let b = render(&tdy::stream::execute_batches(&spec, &p, Limits::default()).unwrap());
        assert_eq!(a, b, "the executors must agree on block {}", w.ordinal);
        assert!(a.contains(want), "block {}: {a}", w.ordinal);
    }
}

/// `tdy fit TARGET FILE` reads the file as one table — the single-file
/// question has no answer for a file holding three. Its refusal says so and
/// names the command that does split it, instead of leaving a header read
/// as data looking like a type problem.
#[test]
fn a_single_file_fit_of_a_stacked_file_names_the_split_it_did_not_do() {
    let (dir, t) = three_pile();
    let out = tdy(&["fit", t.to_str().unwrap(), dir.path().join("report.csv").to_str().unwrap()]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("3 stacked tables") || text.contains("3 tables"), "{text}");
    assert!(text.contains("tdy fit") && text.contains(&t.display().to_string()), "{text}");
}

/// A hand-edited sidecar the loader refuses is discarded and the member is
/// re-planned from the split's own window — which is right, since the window
/// is the one thing the sidecar cannot be trusted about. Doing it in silence
/// is what is wrong: nothing told the person their edit had no effect, and
/// the member reads exactly as it did before. So the refusal is a note.
#[test]
fn a_refused_sidecar_says_so_and_is_re_planned() {
    let (dir, t) = three_pile_accepted();
    // Only the ordinal: the window still names block 2's own lines, so this
    // is a sidecar that contradicts *itself*, which `load_member` refuses.
    edit_window(dir.path(), "report.csv#2", 5, 9, 1);
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("sidecar refused:"), "the refusal is said out loud: {text}");
    assert!(text.contains("ordinal"), "and it carries the loader's own reason: {text}");
    assert!(text.contains("re-planned"), "and what happened instead: {text}");
    let row = text
        .lines()
        .find(|l| l.trim_start().starts_with("report.csv#2 "))
        .unwrap_or_else(|| panic!("no member row: {text}"));
    assert!(!row.contains("(existing spec)"), "re-planned, not reused: {row}");

    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("3000.00"), "{text}");
    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}') WHERE _member = 'report.csv#2'", t.display());
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("1500.00"), "block 2 is block 2 again: {text}");
}

/// A member that reuses the *windowed* spec `tdy fit` wrote for it reads
/// one block, so the split's own wording is true of it: those lines are not
/// read. Reusing the sidecar must not change that text.
#[test]
fn a_windowed_reuse_keeps_the_split_s_own_wording() {
    let (dir, t) = three_pile();
    std::fs::copy(fixture("regions_short_block.csv"), dir.path().join("report.csv")).unwrap();
    assert!(tdy(&["fit", t.to_str().unwrap()]).status.success());
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("(existing spec)"), "the second fit reuses it: {text}");
    assert!(text.contains("a run of 2 line(s) at lines 1–2 was not read"), "{text}");
    assert!(text.contains("accept only if those lines are not part of this dataset"), "{text}");
}

/// The same file with a hand-written *whole-file* spec. The split still
/// found the run, but this spec reads it — so the note that says nothing
/// read those lines, and the review question that asks whether they were
/// data, are both false of the spec in force. The facts are the same; the
/// question a person is asked is the other one, and the gate stays: a
/// whole-file read over a table-shaped extra block is exactly what someone
/// should have to look at.
#[test]
fn a_whole_file_spec_is_asked_the_other_question() {
    use tdy::spec::{ColumnSpec, DType, Extraction, InferenceMethod, ParseSpec, RaggedPolicy, Transform, ValueParsing};
    let (dir, t) = three_pile();
    let f = dir.path().join("report.csv");
    std::fs::copy(fixture("regions_short_block.csv"), &f).unwrap();
    let col = |name: &str, source: &str, dtype: DType| ColumnSpec {
        name: name.into(), source: Some(source.into()), dtype, nullable: false,
        parse: ValueParsing::default(), pointer: None,
    };
    let spec = ParseSpec {
        extraction: Extraction::Delimited {
            delimiter: ';', quote: Some('"'), escape: None, encoding: None, comment: None,
            ragged: RaggedPolicy::PadNulls, region: None,
        },
        transforms: vec![
            Transform::PromoteHeader { rows: 1, join: " ".into() },
            // Both runs carry the same header, and the file is read whole:
            // the repeat (and the blank line between them) is not data.
            Transform::DropRowsMatching { pattern: "^(Datum)?$".into(), column: Some("Datum".into()) },
        ],
        columns: vec![
            col("month", "Datum", DType::Date { format: "%d.%m.%Y".into() }),
            col("region", "Region", DType::Utf8),
            col("amount", "Betrag", DType::Decimal { precision: 14, scale: 2 }),
        ],
        confidence: Some(1.0),
        notes: vec![],
    };
    tdy::sidecar::save_member(&f, None, None, &spec, tdy::sidecar::ProvenanceInfo {
        method: InferenceMethod::Manual, model: None, prompt_version: None, sampled_bytes: None,
    })
    .unwrap();

    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("(hand-written spec)"), "{text}");
    assert!(!text.contains("was not read"), "this spec reads them: {text}");
    assert!(
        text.contains(
            "the split found a run of 2 line(s) at lines 1–2 outside the proper block; \
             this spec reads the whole file"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "this spec reads the whole file including a table-shaped run at lines 1–2 \
             — accept only if that is intended"
        ),
        "{text}"
    );

    let sql = format!("SELECT sum(amount) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    assert!(!out.status.success(), "unaccepted: {}", String::from_utf8_lossy(&out.stdout));

    let out = tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = tdy(&["query", &sql]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    // 100.00 from the short run plus 490 + 500 + 510 from the kept block:
    // the whole file, which is what this spec reads.
    assert!(text.contains("1600.00"), "{text}");
}

/// `#` is how a member says which sheet or which block it is, and a file is
/// free to have one in its name. A file literally called `report.csv#2`
/// beside a `report.csv` the blank-row split reads as three tables gives two
/// members one name — and therefore one sidecar path, `report.csv#2.tdy.toml`,
/// which cannot be two specs. Until now that failed loud only at `--accept`,
/// after both had been fitted and one had overwritten the other's sidecar.
/// It is a fact about the pile, so the pile is refused whole: no member is
/// fitted, no sidecar is written, no lock exists.
#[test]
fn two_members_with_one_name_refuse_the_whole_pile() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three.csv"), dir.path().join("report.csv")).unwrap();
    std::fs::write(
        dir.path().join("report.csv#2"),
        "Datum;Region;Betrag\n05.03.2025;Ost;10.00\n12.03.2025;West;20.00\n",
    )
    .unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files = '*', date_order = 'dmy');").unwrap();

    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("report.csv#2"), "{text}");
    // Both readings are named, not just the name they share.
    assert!(text.contains("the file") && text.contains("block 2"), "{text}");
    assert!(text.contains("rename"), "the remedy: {text}");
    assert!(!dir.path().join("q.tdy.lock").exists(), "no lock: {text}");
    assert!(!dir.path().join("report.csv#2.tdy.toml").exists(), "no sidecar: {text}");

    // A machine caller gets the same refusal as an object, not only as a
    // line on stderr.
    let out = tdy(&["--json", "fit", t.to_str().unwrap()]);
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)));
    assert!(
        v["error"].as_str().unwrap_or_default().contains("report.csv#2"),
        "{v}"
    );
}

/// `exclude` is applied twice: once as a glob over files, in
/// `lockfile::resolve`, and once as an exact member reference, in
/// `expand_units`. One entry can match in both passes — `report.csv#2` is a
/// real file's name *and* block 2 of `report.csv` — and then it drops two
/// different things at once. Nothing said so: the pile reported `2 of 2
/// member(s) fit`, wrote the lock and exited 0, having lost a table. The
/// duplicate-name refusal cannot catch it, because both removals happen
/// before it looks.
#[test]
fn an_exclude_that_names_both_a_file_and_a_member_is_refused() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three.csv"), dir.path().join("report.csv")).unwrap();
    std::fs::write(
        dir.path().join("report.csv#2"),
        "Datum;Region;Betrag\n05.03.2025;Ost;10.00\n12.03.2025;West;20.00\n",
    )
    .unwrap();
    let t = dir.path().join("q.tdy.sql");
    let ddl = |opts: &str| format!("CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files = '*', date_order = 'dmy'{opts});");
    std::fs::write(&t, ddl(", exclude = 'report.csv#2'")).unwrap();

    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("the file `report.csv#2`"), "{text}");
    assert!(text.contains("block 2 of `report.csv`"), "{text}");
    assert!(text.contains("rename"), "the remedy: {text}");
    assert!(!dir.path().join("q.tdy.lock").exists(), "no lock: {text}");

    // The control: an exclude that names only a member still just removes
    // that member. Nothing about the ordinary case moves.
    std::fs::remove_file(dir.path().join("report.csv#2")).unwrap();
    std::fs::write(&t, ddl(", exclude = 'report.csv#3'")).unwrap();
    for n in 1..=2 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("report.csv#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let lock = std::fs::read_to_string(dir.path().join("q.tdy.lock")).unwrap();
    assert!(lock.contains("region = 2") && !lock.contains("region = 3"), "{lock}");
}

/// An `exclude` entry containing `#` can be a plain file's own name rather
/// than a member reference. `lockfile::resolve_excluded`'s glob pass already
/// dropped `odd#name.csv` before `expand_units` ever runs, so the
/// member-reference pass — which finds no member called `odd#name.csv`,
/// because it was never a member at all — must not then say the entry
/// "removes no member". It already removed one, as a file.
#[test]
fn an_exclude_that_removed_a_file_by_glob_is_not_removes_no_member() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three.csv"), dir.path().join("report.csv")).unwrap();
    std::fs::write(dir.path().join("odd#name.csv"), "x,y\n1,2\n").unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(
        &t,
        "CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files = '*', date_order = 'dmy', exclude = 'odd#name.csv');",
    )
    .unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");
    for n in 1..=3 {
        assert!(text.contains(&format!("report.csv#{n}")), "{text}");
    }
    assert!(dir.path().join("q.tdy.lock").exists(), "lock written: {text}");
}

/// The control for the case above: an `exclude` entry with `#` that removes
/// nothing at all — not a file by glob, not a member by reference — is still
/// refused as a typo, exactly as before.
#[test]
fn an_exclude_naming_no_member_anywhere_is_still_refused() {
    let (dir, t) = three_pile();
    let ddl = std::fs::read_to_string(&t).unwrap().replace("files = '*.csv',", "files = '*.csv', exclude = 'report.csv#99',");
    std::fs::write(&t, ddl).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("removes no member"), "{text}");
    assert!(!dir.path().join("q.tdy.lock").exists(), "no lock: {text}");
}

/// The target a statistics export under a banner is meant to become: the
/// file's own header names, bound by `matches`.
fn banner_target(dir: &Path, files: &str) -> PathBuf {
    let t = dir.join("b.tdy.sql");
    std::fs::write(
        &t,
        format!(
            "CREATE TABLE b (state TEXT NOT NULL OPTIONS(matches='State'), y2008 BIGINT NOT NULL OPTIONS(matches='2008'), \
             y2009 BIGINT NOT NULL OPTIONS(matches='2009'), y2010 BIGINT NOT NULL OPTIONS(matches='2010')) \
             WITH (files = '{files}', provenance = 'true');"
        ),
    )
    .unwrap();
    t
}

/// Run `sql` with `DS` standing for the target's dataset.
fn query(t: &Path, sql: &str) -> String {
    let out = tdy(&["query", &sql.replace("DS", &format!("dataset('{}')", t.display()))]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    text
}

/// Banner, header, blank, data, footnotes — the corpus's statistics-export
/// layout as text. Only the data block passes the gates, so the banner and
/// the footnotes are runs nothing read, not members that fit nothing; and
/// the one-line header the blank row cut off is adopted into the block's
/// window, so the columns bind by the file's own names rather than as
/// `col_N`. One plain member, no review.
#[test]
fn a_banner_and_footnotes_are_not_members_and_the_severed_header_is_adopted() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_banner.csv"), dir.path().join("report.csv")).unwrap();
    // The draft reads the table by the file's own header, not positionally,
    // and skips the banner and the footnotes — one field per line is not a
    // table — saying so. The UNEDITED draft is the target.
    let out = tdy(&["draft", dir.path().join("report.csv").to_str().unwrap()]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}");
    let has = |col: &str, m: &str| draft.lines().any(|l| l.trim_start().starts_with(&format!("{col} ")) && l.contains(&format!("matches = '{m}'")));
    assert!(has("state", "State") && has("c_2008", "2008"), "{draft}");
    assert!(!draft.contains("col_"), "no banner or footnote column: {draft}");
    assert!(draft.contains("block 1 (lines 1–6) skipped: one field per line"), "{draft}");
    assert!(draft.contains("block 3 (lines 16–18) skipped: one field per line"), "{draft}");
    let t = dir.path().join("b.tdy.sql");
    std::fs::write(&t, &draft).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("report.csv#"), "one plain member: {text}");
    assert!(!text.contains("REVIEW"), "a banner and footnotes are not table-shaped: {text}");
    assert!(text.contains("lines 1–6 was not read"), "the banner is named: {text}");
    assert!(text.contains("lines 16–18 was not read"), "the footnotes are named: {text}");
    assert!(!text.contains("lines 8–8"), "the header was adopted, not dropped: {text}");
    let sc = std::fs::read_to_string(dir.path().join("report.csv.tdy.toml")).unwrap();
    assert!(sc.contains("source = \"State\""), "bound by name: {sc}");
    let q = query(&t, "SELECT count(*) AS n, sum(c_2008) AS a, sum(c_2009) AS b, sum(c_2010) AS c FROM DS");
    assert!(q.contains("| 5 | 1500 | 1550 | 1600 |"), "{q}");
}

/// The same layout on two sheets: sheet discovery expands the workbook, and
/// each sheet is one table under a banner — a sheet member, not three
/// region members of which two fit nothing.
#[test]
fn a_banner_on_each_sheet_leaves_two_plain_sheet_members() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_banner.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = banner_target(dir.path(), "*.xlsx");
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("book.xlsx#Premise") && text.contains("book.xlsx#Bottles"), "{text}");
    assert!(!text.contains("#Premise#") && !text.contains("#Bottles#"), "no region members: {text}");
    assert!(!text.contains("REVIEW"), "{text}");
    let q = query(&t, "SELECT _member, count(*) AS n, sum(y2008) AS a, sum(y2009) AS b, sum(y2010) AS c FROM DS GROUP BY 1 ORDER BY 1");
    assert!(q.contains("| book.xlsx#Bottles | 5 | 3000 | 3100 | 3200 |"), "{q}");
    assert!(q.contains("| book.xlsx#Premise | 5 | 1500 | 1550 | 1600 |"), "{q}");
}

/// When no block passes the gates the split has nothing to say: the file is
/// asked whole and refused with the ordinary gap report — no `#N` members,
/// no region notes, exactly as before regions existed.
#[test]
fn a_file_no_block_of_which_fits_gets_the_ordinary_gap_report() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_three.csv"), dir.path().join("report.csv")).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (kunde TEXT NOT NULL, menge BIGINT NOT NULL) WITH (files = '*.csv');").unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("report.csv") && text.contains("GAP"), "{text}");
    assert!(!text.contains("report.csv#"), "no region members: {text}");
    assert!(!text.contains("split at blank rows") && !text.contains("not read"), "no region notes: {text}");
}

/// A block that fails the gates but is as wide as the block that passed is
/// the one discarded run a person must rule on: it looks like a table.
#[test]
fn a_table_shaped_block_that_fails_the_gates_still_waits_on_a_person() {
    let (dir, t) = three_pile();
    let text = "Datum;Region;Betrag\n05.01.2025;Ost;190.00\n12.01.2025;West;200.00\n19.01.2025;Nord;210.00\n\n\
                Notiz;Stand;Vermerk\nfolgt;offen;siehe unten\nfolgt;offen;siehe unten\n";
    std::fs::write(dir.path().join("report.csv"), text).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("report.csv#"), "the failing block is not a member: {text}");
    assert!(text.contains("REVIEW: a run of 3 line(s) at lines 6–8 was not read"), "{text}");
    assert!(text.contains("REVIEW"), "a table-shaped discarded block waits on a person: {text}");
    let out = tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(query(&t, "SELECT sum(amount) AS total FROM DS").contains("| 600.00 |"));
}

/// The split's own answer for the banner layout: the one-line header the
/// blank row cut off is a dropped run directly above the block, as wide as
/// it — a candidate header run (`header_run`), adopted only by the framing
/// step and only for a block with no header of its own. Widths are counted
/// with the table's separator, not one a banner and a footnote block
/// out-voted it on. Gating then keeps the table alone, renumbered as
/// block 1, and the rest become dropped runs.
#[test]
fn a_severed_header_is_a_candidate_and_gating_keeps_the_table() {
    let want = [
        RowWindow { start: 0, end: 6, ordinal: 1 },
        RowWindow { start: 9, end: 14, ordinal: 2 },
        RowWindow { start: 15, end: 18, ordinal: 3 },
    ];
    let header = tdy::engine::DroppedRun { start: 7, end: 8, width: 4, widest: 4, last_width: 4 };
    let r = tdy::engine::regions_of(&fixture("regions_banner.csv"), None, Limits::default()).unwrap();
    assert_eq!(r.windows, want);
    assert_eq!(r.dropped, [header], "{r:?}");
    assert_eq!(r.window_widths, [1, 4, 1]);
    assert_eq!(r.header_run(1), Some(tdy::engine::HeaderRun::Dropped(0)));
    assert_eq!(r.header_run(0), None);
    assert_eq!(r.header_run(2), None, "the header sits above block 2, not below it");
    let x = tdy::engine::regions_of(&fixture("regions_banner.xlsx"), Some("Bottles"), Limits::default()).unwrap();
    assert_eq!(x.windows, want);
    assert_eq!(x.window_widths, [1, 4, 1]);

    let mut a = r.clone();
    a.adopt(1, tdy::engine::HeaderRun::Dropped(0));
    assert_eq!(a.windows[1], RowWindow { start: 7, end: 14, ordinal: 2 });
    assert!(a.dropped.is_empty());
    let g = a.gated(&[false, true, false]);
    assert_eq!(g.windows, [RowWindow { start: 7, end: 14, ordinal: 1 }]);
    assert_eq!(g.block_width, 4);
    assert_eq!(
        g.dropped,
        [tdy::engine::DroppedRun { start: 0, end: 6, width: 1, widest: 1, last_width: 1 }, tdy::engine::DroppedRun { start: 15, end: 18, width: 1, widest: 1, last_width: 1 }]
    );
    assert_eq!(g.table_shaped().count(), 0);
    assert_eq!(r.gated(&[false, false, false]), tdy::engine::Regions::default(), "none pass: read whole");

    // Header, blank, data and nothing else: one block and a candidate
    // header above it, decided by the framing step like any other.
    let dir = tempfile::TempDir::new().unwrap();
    let p = dir.path().join("h.csv");
    std::fs::write(&p, "a;b\n\n1;2\n3;4\n5;6\n").unwrap();
    let h = tdy::engine::regions_of(&p, None, Limits::default()).unwrap();
    assert_eq!(h.windows, [RowWindow { start: 2, end: 5, ordinal: 1 }]);
    assert_eq!(h.header_run(0), Some(tdy::engine::HeaderRun::Dropped(0)));
}

/// "Table-shaped" is any row of the run holding two or more fields, not the
/// run's first row matching the block's first row. The block under a
/// one-cell title measures 1 wide by its first row, so a 72-cell row below
/// it matched nothing and went unreviewed (the corpus's
/// `infrastructure-data-may-2020.xlsx`, sheet `ch$stocks_and_USpop`, whose
/// "US population" row sits apart from the table).
#[test]
fn a_wide_row_under_a_one_cell_title_is_table_shaped() {
    let r = tdy::engine::Regions {
        windows: vec![RowWindow { start: 0, end: 109, ordinal: 1 }],
        dropped: vec![tdy::engine::DroppedRun { start: 111, end: 112, width: 72, widest: 72, last_width: 72 }],
        block_width: 1,
        window_widths: vec![1],
        window_widest: vec![73],
        window_last_widths: vec![1],
    };
    assert_eq!(r.table_shaped().count(), 1);
    // A one-cell line over a wider table stays unreviewed; over a block
    // that is itself one cell wide on its first row it is as wide as the
    // table, which is the other rule.
    let one = vec![tdy::engine::DroppedRun { start: 111, end: 112, width: 1, widest: 1, last_width: 1 }];
    let r = tdy::engine::Regions { dropped: one.clone(), block_width: 4, ..r };
    assert_eq!(r.table_shaped().count(), 0);
    let r = tdy::engine::Regions { dropped: one, block_width: 1, ..r };
    assert_eq!(r.table_shaped().count(), 1);
    // The same layout as text, through the split itself: the separator is
    // the table's, found from its widest row, not from the one-cell title.
    let dir = tempfile::TempDir::new().unwrap();
    let p = dir.path().join("t.csv");
    std::fs::write(&p, "Real net stock\nkind;y1;y2\nroads;1;2\nrails;3;4\n\nUS population;5;6\n").unwrap();
    let r = tdy::engine::regions_of(&p, None, Limits::default()).unwrap();
    assert_eq!(r.windows, [RowWindow { start: 0, end: 4, ordinal: 1 }]);
    assert_eq!(r.table_shaped().count(), 1, "{r:?}");
}

/// A lone data row as wide as the table, a blank line, then the table with
/// its own header: the table's header is its own, so nothing is adopted —
/// the lone row is a data-like run nothing read, and waits on a person.
/// (Before adoption asked whether the block had a header, the lone row was
/// adopted and the file refused on a header made of data — loud, but for
/// the wrong reason.)
#[test]
fn a_lone_row_above_a_headed_table_is_not_adopted() {
    let (_d, t) = three_pile();
    std::fs::write(
        _d.path().join("report.csv"),
        "05.01.2025;Ost;100.00\n\nDatum;Region;Betrag\n12.01.2025;West;200.00\n19.01.2025;Nord;210.00\n26.01.2025;Ost;190.00\n",
    )
    .unwrap();
    waits_then_reads(&t, "REVIEW: a run of 1 line(s) at lines 1–1 was not read", "amount", "600.00");
}

/// A blank row proves a boundary; only a header tells one block from the
/// next. Three headerless blocks of one width are indistinguishable from
/// one table with blank lines in it, so the file is read whole — one plain
/// member, no `#N`, no region notes — exactly as before regions.
#[test]
fn headerless_blocks_are_not_candidates_and_the_file_is_read_whole() {
    let dir = tempfile::TempDir::new().unwrap();
    let rows = |m: &str| format!("05.{m}.2025;Ost;190.00\n12.{m}.2025;West;200.00\n19.{m}.2025;Nord;210.00\n");
    std::fs::write(dir.path().join("report.csv"), format!("{}\n{}\n{}", rows("01"), rows("02"), rows("03"))).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, "CREATE TABLE q (col_1 TEXT, col_2 TEXT, col_3 TEXT) WITH (files = '*.csv', provenance = 'true');").unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("report.csv#") && !text.contains("REVIEW"), "{text}");
    assert!(!text.contains("split at blank rows") && !text.contains("not read"), "no region notes: {text}");
    let q = query(&t, "SELECT count(*) AS n FROM DS");
    assert!(q.contains("| 9 "), "the whole file: {q}");
}

/// The corpus's ttb sheet, reduced. Against a positional target — what the
/// whole-sheet draft declared before `draft` split sheets — the banner and
/// the two-cell footnote block used to pass by position alone; neither has
/// a header, so neither is a candidate, no block passes, and the sheet is
/// read whole — the pre-regions reading, unreviewed for a positional
/// target. Against a by-name target the table is
/// the one block that passes, bound by name, and the footnote block is a
/// data-like run nothing read, so it waits on a person.
#[test]
fn a_headerless_footnote_block_cannot_stand_in_for_the_sheet() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_footnoted.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = dir.path().join("d.tdy.sql");
    std::fs::write(&t, "CREATE TABLE d (col_1 TEXT, col_2 TEXT, col_3 BIGINT, col_4 BIGINT) WITH (files = '*.xlsx');").unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("book.xlsx#"), "{text}");
    assert!(!text.contains("not read") && !text.contains("split at blank rows"), "read whole: {text}");
    // No review, although the split saw a headed table the target cannot
    // bind: the drafted target is purely positional (`col_N`), which binds
    // by position by construction, so the failure is no evidence of a wrong
    // reading — the whole-sheet frame is the pre-regions reading. The
    // "this file is read whole" question is for by-name targets only
    // (`Target::names_a_column`); asked here it would always be answered yes.
    assert!(!text.contains("REVIEW"), "{text}");

    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_footnoted.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = banner_target(dir.path(), "*.xlsx");
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("book.xlsx#"), "one member: {text}");
    assert!(text.contains("state<-\"State\""), "bound by name: {text}");
    assert!(text.contains("lines 16–18 was not read"), "the footnote block is named: {text}");
    assert!(text.contains("REVIEW"), "two cells a row is data-like: {text}");
    let out = tdy(&["fit", t.to_str().unwrap(), "--accept", "book.xlsx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q = query(&t, "SELECT count(*) AS n, sum(y2008) AS a, sum(y2009) AS b, sum(y2010) AS c FROM DS");
    assert!(q.contains("| 5 | 1500 | 1550 | 1600 |"), "{q}");
}

/// A pile of one `report.csv` with `content`, under `ddl`.
fn pile(content: &str, ddl: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("report.csv"), content).unwrap();
    let t = dir.path().join("q.tdy.sql");
    std::fs::write(&t, ddl).unwrap();
    (dir, t)
}

/// Fit; the one member waits on a person with `reason`; `dataset()` refuses
/// it; after `--accept report.csv` the sum of `col` is `want`.
fn waits_then_reads(t: &Path, reason: &str, col: &str, want: &str) {
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("report.csv#"), "{text}");
    assert!(text.contains(reason), "{reason}: {text}");
    let sql = format!("SELECT sum({col}) AS total FROM dataset('{}')", t.display());
    let out = tdy(&["query", &sql]);
    assert!(!out.status.success(), "unaccepted: {}", String::from_utf8_lossy(&out.stdout));
    let out = tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q = query(t, &format!("SELECT sum({col}) AS total FROM DS"));
    assert!(q.contains(&format!("| {want} |")), "{want}: {q}");
}

/// A one-column table's continuation is one field per row — exactly what a
/// banner is — but it is as wide as the table, so it is data-like: the
/// original same-width rule, OR'd with "any row holds two fields".
#[test]
fn a_one_column_tables_continuation_waits_on_a_person() {
    let ddl = "CREATE TABLE q (amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Betrag')) WITH (files='*.csv');";
    let (_d, t) = pile("Betrag\n100.00\n200.00\n300.00\n400.00\n\n500.00\n600.00\n700.00\n", ddl);
    waits_then_reads(&t, "REVIEW: a run of 3 line(s) at lines 7–9 was not read", "amount", "1000.00");
    let (_d, t) = pile("Betrag\n100.00\n200.00\n300.00\n400.00\n\n500.00\n600.00\n", ddl);
    waits_then_reads(&t, "REVIEW: a run of 2 line(s) at lines 7–8 was not read", "amount", "1000.00");
}

/// A `"` in the middle of a field (12-inch pipe) is a character, not a
/// quote: the row has three fields and is data-like.
#[test]
fn a_mid_field_quote_does_not_hide_a_data_row() {
    let ddl = "CREATE TABLE q (item TEXT NOT NULL OPTIONS(matches='Item'), qty BIGINT NOT NULL OPTIONS(matches='Qty'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Amount')) WITH (files='*.csv');";
    let (_d, t) = pile("Item;Qty;Amount\nRohr 10mm;1;10.00\nRohr 20mm;2;20.00\nRohr 30mm;3;30.00\n\nRohr 12\";5;60.00\n", ddl);
    waits_then_reads(&t, "REVIEW: a run of 1 line(s) at lines 6–6 was not read", "amount", "60.00");
}

/// Fit the renumbering pile (`file` copied as `name`) against `matches`;
/// accept members `1..=n`; return the dataset's total.
fn renumber_round(dir: &Path, name: &str, matches: &str, n: u32) -> (String, String) {
    let t = dir.join("q.tdy.sql");
    let ext = name.rsplit('.').next().unwrap();
    std::fs::write(&t, format!("CREATE TABLE q (month DATE NOT NULL OPTIONS(matches='Datum'), region TEXT NOT NULL OPTIONS(matches='Region'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='{matches}')) WITH (files = '*.{ext}', date_order = 'dmy');")).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let fit = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{fit}{}", String::from_utf8_lossy(&out.stderr));
    let lock = std::fs::read_to_string(dir.join("q.tdy.lock")).unwrap();
    assert_eq!(lock.matches("accepted = true").count(), 0, "nothing carried over a renumbering: {lock}");
    for i in 1..=n {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("{name}#{i}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    (fit, query(&t, "SELECT sum(amount) AS total FROM DS"))
}

/// The blocks that pass are numbered among themselves, so a declaration that
/// lets one more block through renumbers the rest, and the sidecar written
/// for `#1` now names `#2`'s rows. Reusing it read one block twice and lost
/// another (3300.00 where the file holds 2406.00). A tool-written sidecar
/// whose window is not its member's block is re-planned, saying so; nothing
/// accepted carries over, since the question asked changed with the count.
#[test]
fn a_renumbered_sheet_region_is_re_planned_not_reused() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_renumber.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let (_, total) = renumber_round(dir.path(), "book.xlsx", "Betrag", 2);
    assert!(total.contains("| 2400.00 |"), "{total}");
    let (fit, total) = renumber_round(dir.path(), "book.xlsx", "Betrag, Menge", 3);
    assert!(fit.contains("sidecar window was block 1") && fit.contains("re-planned"), "{fit}");
    assert!(!fit.contains("existing spec"), "{fit}");
    assert!(total.contains("| 2406.00 |"), "{total}");
}

/// The text twin: re-planned the same way rather than stuck on CONTRADICTS,
/// which would leave a person deleting tdy's own sidecars by hand.
#[test]
fn a_renumbered_text_region_is_re_planned_not_contradicted() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_renumber.csv"), dir.path().join("report.csv")).unwrap();
    let (_, total) = renumber_round(dir.path(), "report.csv", "Betrag", 2);
    assert!(total.contains("| 2400.00 |"), "{total}");
    let (fit, total) = renumber_round(dir.path(), "report.csv", "Betrag, Menge", 3);
    assert!(fit.contains("sidecar window was block 1 (lines 6–9), the split now gives block 1 (lines 1–4); re-planned"), "{fit}");
    assert!(!fit.contains("CONTRADICTS"), "{fit}");
    assert!(total.contains("| 2406.00 |"), "{total}");
}

/// All-TEXT data under its own header, with a same-width line above it: the
/// block has a header of its own, so the line above is not adopted (it was,
/// and `Meier;Bern` became the header and `Name;City` a data row, with no
/// note and no review). It is a run nothing read, two fields wide.
#[test]
fn a_same_width_line_above_a_headed_text_table_is_not_its_header() {
    let ddl = "CREATE TABLE q (name TEXT NOT NULL OPTIONS(matches='Name'), city TEXT NOT NULL OPTIONS(matches='City')) WITH (files='*.csv', provenance='true');";
    let (dir, t) = pile("Meier;Bern\n\nName;City\nMuster;Zürich\nHuber;Genf\nKeller;Basel\n", ddl);
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("name<-\"Name\"") && text.contains("city<-\"City\""), "bound by name: {text}");
    assert!(text.contains("REVIEW: a run of 1 line(s) at lines 1–1 was not read"), "{text}");
    tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]);
    let q = query(&t, "SELECT name FROM DS ORDER BY name");
    assert!(q.contains("| Huber ") && q.contains("| Keller ") && q.contains("| Muster "), "{q}");
    assert!(!q.contains("Name") && !q.contains("Meier"), "{q}");
    let _ = dir;
}

/// A two-field title over a headed table and a one-line source note under
/// it: one member bound by name; the title is data-like and reviewed.
#[test]
fn a_two_field_title_over_a_headed_table_is_reviewed_not_adopted() {
    let ddl = "CREATE TABLE q (state TEXT NOT NULL OPTIONS(matches='State'), amount DECIMAL(14,2) NOT NULL OPTIONS(matches='Amount')) WITH (files='*.csv', provenance='true');";
    let (_d, t) = pile("Sales report;Q1 2025\n\nState;Amount\nBern;100.00\nZug;200.00\nUri;300.00\n\nSource: FSO\n", ddl);
    waits_then_reads(&t, "REVIEW: a run of 1 line(s) at lines 1–1 was not read", "amount", "600.00");
}

/// A workbook where only one sheet holds the table is a plain member, and
/// its split must still read that sheet: "a workbook with several sheets"
/// gave no sheet to split, the banner was read as data, and the member was
/// refused where the same sheet alone fits.
#[test]
fn the_one_fitting_sheet_of_a_workbook_is_split_and_fits() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_banner_notes.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = banner_target(dir.path(), "*.xlsx");
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("book.xlsx#") && !text.contains("REVIEW"), "{text}");
    let q = query(&t, "SELECT count(*) AS n, sum(y2008) AS a, sum(y2009) AS b, sum(y2010) AS c FROM DS");
    assert!(q.contains("| 5 | 1500 | 1550 | 1600 |"), "{q}");
}

/// A block that binds none of the declared columns is not the table, even
/// when every column is declared absent-allowed: it "fit" by filling every
/// column with NULL, and became a member contributing rows of nothing.
#[test]
fn a_block_that_binds_no_declared_column_does_not_pass() {
    let ddl = "CREATE TABLE q (state TEXT OPTIONS(matches='State', if_missing='null'), amount DECIMAL(14,2) OPTIONS(matches='Amount', if_missing='null')) WITH (files='*.csv', provenance='true');";
    let (_d, t) = pile("State;Amount\nBern;100.00\nZug;200.00\nUri;300.00\n\nNote;Source\nrevised;FSO\nestimated;FSO\n", ddl);
    waits_then_reads(&t, "REVIEW: a run of 3 line(s) at lines 6–8 was not read", "amount", "600.00");
    let q = query(&t, "SELECT count(*) AS n FROM DS");
    assert!(q.contains("| 3 "), "{q}");
}

/// A one-column file with a blank line in it has no banner to skip: every
/// block is one field wide, so the draft says that and drafts the file whole.
#[test]
fn a_stacked_one_column_file_is_drafted_whole() {
    let (dir, _t) = pile("Betrag\n100.00\n200.00\n300.00\n400.00\n\n500.00\n600.00\n700.00\n", "");
    let out = tdy(&["draft", dir.path().join("report.csv").to_str().unwrap()]);
    let draft = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{draft}");
    assert!(draft.contains("report.csv: all blocks one field wide; drafted whole"), "{draft}");
    assert!(!draft.contains("skipped"), "{draft}");
    assert!(draft.contains("matches = 'Betrag'"), "{draft}");
}

/// Draft, then fit the UNEDITED draft: the realistic route. A one-window
/// split with a line dropped above it used to fall through to a whole-file
/// draft that declared the line's values as columns; the fit then found no
/// block passing, read the file whole, and returned the real header as a
/// data row with no note and no review.
fn draft_then_fit(content: &str) -> (tempfile::TempDir, PathBuf, String) {
    let (dir, _) = pile(content, "");
    // As a person runs it: in the directory, `tdy draft report.csv`.
    let out = tdy_in(dir.path(), &["draft", "report.csv"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let t = dir.path().join("d.tdy.sql");
    std::fs::write(&t, &out.stdout).unwrap();
    let out = tdy_in(dir.path(), &["fit", "d.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    (dir, t, text)
}

#[test]
fn the_unedited_draft_of_a_headed_table_under_a_line_binds_by_name() {
    let (_d, t, text) = draft_then_fit("Meier;Bern\n\nName;City\nMuster;Zürich\nHuber;Genf\nKeller;Basel\n");
    assert!(text.contains("name<-\"Name\"") && text.contains("city<-\"City\""), "{text}");
    assert!(text.contains("REVIEW: a run of 1 line(s) at lines 1–1 was not read"), "{text}");
    let out = tdy(&["query", &format!("SELECT count(*) AS n FROM dataset('{}')", t.display())]);
    assert!(!out.status.success(), "unaccepted");
    let out = tdy_in(_d.path(), &["fit", "d.tdy.sql", "--accept", "report.csv"]);
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let q = query(&t, "SELECT name FROM DS ORDER BY name");
    assert!(q.contains("| Huber ") && q.contains("| Keller ") && q.contains("| Muster "), "{q}");
    assert!(!q.contains("| Name ") && !q.contains("Meier"), "{q}");
    assert!(query(&t, "SELECT count(*) AS n FROM DS").contains("| 3 |"));
}

#[test]
fn the_unedited_draft_of_a_titled_report_binds_by_name() {
    let (_d, t, text) = draft_then_fit("Sales report;Q1 2025\n\nState;Amount\nBern;100.00\nZug;200.00\nUri;300.00\n\nSource: FSO\n");
    assert!(text.contains("state<-\"State\""), "{text}");
    assert!(text.contains("REVIEW: a run of 1 line(s) at lines 1–1 was not read"), "{text}");
    let out = tdy(&["query", &format!("SELECT count(*) AS n FROM dataset('{}')", t.display())]);
    assert!(!out.status.success(), "unaccepted");
    let out = tdy_in(_d.path(), &["fit", "d.tdy.sql", "--accept", "report.csv"]);
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(query(&t, "SELECT count(*) AS n, sum(amount) AS total FROM DS").contains("| 3 | 600.00 |"));
}

/// No block passes, so the file is read whole — but the split saw a table
/// with its own header there, and reading past it is a judgement: the
/// whole-file member says so and waits on a person.
#[test]
fn a_headed_block_that_does_not_fit_makes_the_whole_file_read_a_question() {
    let ddl = "CREATE TABLE q (meier TEXT NOT NULL OPTIONS(matches='Meier'), bern TEXT NOT NULL OPTIONS(matches='Bern')) WITH (files='*.csv');";
    let (_d, t) = pile("Meier;Bern\n\nName;City\nMuster;Zürich\nHuber;Genf\nKeller;Basel\n", ddl);
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("report.csv#"), "{text}");
    // `Name;City` over text is a plausible header, so the question is asked.
    assert!(
        text.contains("REVIEW: the split found a table with its own header at lines 3–6 that does not fit the declared table; this file is read whole — accept only if that is intended"),
        "{text}"
    );
    assert!(!text.contains("reads like data"), "{text}");
    let out = tdy(&["query", &format!("SELECT count(*) AS n FROM dataset('{}')", t.display())]);
    assert!(!out.status.success(), "unaccepted");
    assert!(tdy(&["fit", t.to_str().unwrap(), "--accept", "report.csv"]).status.success());
    assert!(query(&t, "SELECT count(*) AS n FROM DS").contains("| 4 |"));
}

/// The corpus's ADP-31 state tables: title rows, the header on row 4, a
/// total row, a blank row, then the states. The state block has no header
/// of its own, but the block sniffer promotes `Alabama | 88165 | 0 | n/a |
/// n/a` as one; that is a number over a numeric column, i.e. data, so the
/// sheet read whole against its by-name draft asks nothing — it only notes
/// the block. (The cost, recorded in the docs: a by-name target that misses
/// a year-headed block gets the note, not a review.)
///
/// Nor is the run above the states adopted as their header run: it is the
/// header AND the "United States" total, so its last row is data, and an
/// adopted frame's header would end one row short of it. Adopting it would
/// make the states a block that leaves Puerto Rico outside — nine rows and
/// a question, where the whole read is all ten.
#[test]
fn a_block_whose_promoted_header_is_data_does_not_question_the_whole_read() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_statetable.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let out = tdy_in(dir.path(), &["draft", "book.xlsx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(dir.path().join("d.tdy.sql"), &out.stdout).unwrap();
    let out = tdy_in(dir.path(), &["fit", "d.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("book.xlsx#"), "one whole-sheet member: {text}");
    assert!(text.contains("state<-\"State\""), "bound by name: {text}");
    assert!(!text.contains("REVIEW"), "{text}");
    assert!(text.contains("note: the split found a block at lines 7–14 whose header reads like data"), "{text}");
    assert!(!text.contains("adopted from lines"), "{text}");
    // `count(*)` and `count(state)` alike: a whole-sheet read skips the
    // sheet's interior blank rows, as a region read and a text read do,
    // rather than keeping them as all-NULL rows that `count(*)` counts.
    let q = query(
        &dir.path().join("d.tdy.sql"),
        "SELECT count(*) AS n, count(state) AS s, sum(all_workers_in_the_labor_force) AS w FROM DS",
    );
    assert!(q.contains("| 10 | 10 | 32816265 |"), "{q}");
}

/// Official statistics put the title lines and the header in one run, then a
/// blank row, then the body — twice, stacked. Each body has no header of its
/// own, so it adopts the whole run above it: its frame skips the titles and
/// promotes the header, both tables bind by name, and each is a region
/// member waiting on a person like any other stacked table.
fn two_statetables_bind_by_name(fixture_name: &str, as_name: &str) {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture(fixture_name), dir.path().join(as_name)).unwrap();
    let t = dir.path().join("w.tdy.sql");
    std::fs::write(
        &t,
        "CREATE TABLE w (state TEXT NOT NULL OPTIONS(matches='State'), \
         all_workers BIGINT NOT NULL OPTIONS(matches='All workers'), \
         actors BIGINT NOT NULL OPTIONS(matches='Actors')) WITH (files = '{as_name}', provenance = 'true');"
            .replace("{as_name}", as_name),
    )
    .unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    for n in 1..=2 {
        assert!(text.contains(&format!("{as_name}#{n}")), "{text}");
        assert!(
            text.contains(&format!("REVIEW: table {n} of 2 in this file, split at blank rows")),
            "{text}"
        );
    }
    assert!(!text.contains(&format!("{as_name}#3")), "the title runs are not members: {text}");
    assert_eq!(text.matches("state<-\"State\"").count(), 2, "bound by name: {text}");
    assert!(!text.contains("reads like data"), "{text}");
    // The bodies promote no header of their own (`Alabama | 88165 | 10` is
    // not taken as one), so the run is adopted by a headerless block and no
    // row is read as data: the standing "table i of n" reason is the only one.
    assert!(!text.contains("is read as data"), "{text}");
    let out = tdy(&["query", &format!("SELECT count(*) AS n FROM dataset('{}')", t.display())]);
    assert!(!out.status.success(), "unaccepted");
    for n in 1..=2 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("{as_name}#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let q = query(&t, "SELECT _member, count(*) AS n, sum(all_workers) AS w, sum(actors) AS a FROM DS GROUP BY 1 ORDER BY 1");
    assert!(q.contains(&format!("| {as_name}#1 | 5 | 3012640 | 965 ")), "{q}");
    assert!(q.contains(&format!("| {as_name}#2 | 5 | 3032000 | 1024 ")), "{q}");
}

#[test]
fn title_lines_and_header_in_one_run_are_adopted_whole_on_a_sheet() {
    two_statetables_bind_by_name("regions_two_statetables.xlsx", "book.xlsx");
}

#[test]
fn title_lines_and_header_in_one_run_are_adopted_whole_in_text() {
    two_statetables_bind_by_name("regions_two_statetables.csv", "report.csv");
}

/// One table in that layout, under a two-line title, as text: the run above
/// the body is two lines (title, header), below the three-row minimum, so
/// it is a dropped run — adopted whole all the same, one plain member, no
/// review, nothing named as unread.
#[test]
fn a_two_line_title_and_header_run_is_adopted_into_the_one_block() {
    let (_d, t, text) = draft_then_fit("Table 1. Workers by state\nState;All workers;Actors\n\nAlabama;88165;10\nAlaska;26875;0\nArizona;1033370;45\n");
    assert!(text.contains("state<-\"State\""), "{text}");
    assert!(!text.contains("REVIEW") && !text.contains("not read"), "{text}");
    assert!(query(&t, "SELECT count(*) AS n, sum(all_workers) AS w FROM DS").contains("| 3 | 1148410 |"));
}

/// The contrived layout the design page records as the cost of adoption: a
/// one-row run `Kanton;Betrag`, a blank row, then a block whose promoted
/// header `Region;2024` reads like data (a number over a numeric column).
/// Against a target naming `Kanton`/`Betrag` the run is adopted and
/// `Region | 2024` is read as a data row — the literal reading. That is a
/// judgement, not a proof (a title line over a year-headed table is the
/// same shape), so the member waits on a person. See
/// docs/design/2026-09-08-regions.md §4.
#[test]
fn an_adopted_header_over_a_promoted_one_waits_on_a_person() {
    let ddl = "CREATE TABLE q (kanton TEXT NOT NULL OPTIONS(matches='Kanton'), betrag BIGINT NOT NULL OPTIONS(matches='Betrag')) WITH (files='*.csv');";
    let (_d, t) = pile("Kanton;Betrag\n\nRegion;2024\nBern;100\nZug;200\nUri;300\n", ddl);
    waits_then_reads(
        &t,
        "REVIEW: row 3 (`Region | 2024`) is read as data under the header adopted from lines 1–1 — accept only if that row is data, not this table's header",
        "betrag",
        "2624 ",
    );
    assert!(query(&t, "SELECT kanton FROM DS ORDER BY betrag DESC LIMIT 1").contains("| Region "));
}

/// A title line over a year-headed table — the shape the adoption above
/// cannot tell from it. Draft never adopts over a header the block's own
/// frame promoted, so the UNEDITED draft declares the block's own columns,
/// binds them by name, and the title line is a data-like run nothing read,
/// waiting on a person. Adopting there drafted `sales_report`/`q1_2025`,
/// fit with only a note and served `State | 2024` as a row: 2624, not 600.
fn year_headed_under_a_title(content: &str, first: &str, first_src: &str) {
    let (d, t, text) = draft_then_fit(content);
    assert!(text.contains(&format!("{first}<-\"{first_src}\"")) && text.contains("c_2024<-\"2024\""), "{text}");
    assert!(text.contains("REVIEW: a run of 1 line(s) at lines 1–1 was not read"), "{text}");
    assert!(!text.contains("adopted from lines"), "{text}");
    let out = tdy(&["query", &format!("SELECT count(*) AS n FROM dataset('{}')", t.display())]);
    assert!(!out.status.success(), "unaccepted");
    assert!(tdy_in(d.path(), &["fit", "d.tdy.sql", "--accept", "report.csv"]).status.success());
    let q = query(&t, "SELECT count(*) AS n, sum(c_2024) AS total FROM DS");
    assert!(q.contains("| 3 | 600"), "{q}");
}

#[test]
fn the_unedited_draft_of_a_year_headed_table_under_a_title_binds_its_own_header() {
    year_headed_under_a_title("Sales report;Q1 2025\n\nState;2024\nBern;100.00\nZug;200.00\nUri;300.00\n", "state", "State");
    year_headed_under_a_title("Q1 report;CHF\n\nRegion;2024\nBern;100.00\nZug;200.00\nUri;300.00\n", "region", "Region");
    year_headed_under_a_title("Kanton;Betrag\n\nRegion;2024\nBern;100\nZug;200\nUri;300\n", "region", "Region");
}

/// The adoption is gated: a header run whose frame does not pass against the
/// target leaves the block exactly as it was. Here the target binds
/// `Region;2024` itself, so the block keeps that header and the one-row run
/// above it stays a data-like run nothing read, waiting on a person.
#[test]
fn an_adoption_that_fails_the_gates_leaves_the_block_as_it_was() {
    let ddl = "CREATE TABLE q (region TEXT NOT NULL OPTIONS(matches='Region'), y2024 BIGINT NOT NULL OPTIONS(matches='2024')) WITH (files='*.csv');";
    let (_d, t) = pile("Kanton;Betrag\n\nRegion;2024\nBern;100\nZug;200\nUri;300\n", ddl);
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("region<-\"Region\""), "{text}");
    assert!(!text.contains("adopted from lines"), "{text}");
    waits_then_reads(&t, "REVIEW: a run of 1 line(s) at lines 1–1 was not read", "y2024", "600  ");
}

/// `tdy draft` splits a workbook's sheet as it splits a text file: the
/// banner is skipped (one cell a row), the footnote block too (no header of
/// its own, as it is no `fit` candidate), the header the blank row cut off
/// is adopted, and the table drafts by name. The UNEDITED draft fits: one
/// member, bound by name, the footnote block a data-like run nothing read.
#[test]
fn the_draft_of_a_footnoted_sheet_binds_by_name_and_fits() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_footnoted.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let out = tdy_in(dir.path(), &["draft", "book.xlsx"]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}{}", String::from_utf8_lossy(&out.stderr));
    let has = |col: &str, m: &str| draft.lines().any(|l| l.trim_start().starts_with(&format!("{col} ")) && l.contains(&format!("matches = '{m}'")));
    assert!(has("state", "State") && has("c_2008", "2008") && has("c_2010", "2010"), "{draft}");
    assert!(!draft.contains("col_"), "{draft}");
    assert!(draft.contains("book.xlsx: block 1 (lines 1–6) skipped: one field per line"), "{draft}");
    assert!(draft.contains("book.xlsx: block 3 (lines 16–18) skipped: no header of its own"), "{draft}");
    std::fs::write(dir.path().join("d.tdy.sql"), &draft).unwrap();
    let out = tdy_in(dir.path(), &["fit", "d.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("book.xlsx#"), "one member: {text}");
    assert!(text.contains("state<-\"State\""), "{text}");
    assert!(text.contains("lines 16–18 was not read"), "{text}");
    assert!(tdy_in(dir.path(), &["fit", "d.tdy.sql", "--accept", "book.xlsx"]).status.success());
    let q = query(&dir.path().join("d.tdy.sql"), "SELECT count(*) AS n, sum(c_2008) AS a, sum(c_2009) AS b, sum(c_2010) AS c FROM DS");
    assert!(q.contains("| 5 | 1500 | 1550 | 1600 |"), "{q}");
}

/// Two identical sheets, each a table under a banner: the draft splits the
/// sheet the whole-file sniff reads, declares ONE column set by name, and
/// the unedited draft fits both sheets as members.
#[test]
fn the_draft_of_a_banner_workbook_declares_one_column_set_and_fits() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_banner.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let out = tdy_in(dir.path(), &["draft", "book.xlsx"]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(draft.matches("matches = 'State'").count(), 1, "{draft}");
    assert!(draft.contains("c_2009 BIGINT OPTIONS(matches = '2009')"), "{draft}");
    assert!(!draft.contains("col_") && !draft.contains("only in"), "{draft}");
    assert!(draft.contains("book.xlsx#Premise: block 3 (lines 16–18) skipped: one field per line"), "{draft}");
    let t = dir.path().join("d.tdy.sql");
    std::fs::write(&t, &draft).unwrap();
    let out = tdy_in(dir.path(), &["fit", "d.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("book.xlsx#Premise") && text.contains("book.xlsx#Bottles") && !text.contains("REVIEW"), "{text}");
    let q = query(&t, "SELECT count(*) AS n, sum(c_2008) AS a FROM DS");
    assert!(q.contains("| 10 | 4500 |"), "{q}");
}

/// Two stacked tables on one sheet, each under its own title-and-header
/// run: the draft labels each block as `fit` names its member — `book.xlsx#i`,
/// since a one-sheet workbook's member stays plain — declares the one shared
/// column set by name, and the unedited draft fits both blocks, each
/// accepted by the label the draft printed.
#[test]
fn the_draft_of_stacked_tables_on_a_sheet_labels_each_block() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_two_statetables.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let out = tdy_in(dir.path(), &["draft", "book.xlsx"]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}{}", String::from_utf8_lossy(&out.stderr));
    assert!(draft.contains("book.xlsx holds 2 stacked tables; each is drafted as book.xlsx#i"), "{draft}");
    assert!(draft.contains("all_workers BIGINT OPTIONS(matches = 'All workers')"), "{draft}");
    let t = dir.path().join("d.tdy.sql");
    std::fs::write(&t, &draft).unwrap();
    let out = tdy_in(dir.path(), &["fit", "d.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("book.xlsx#1") && text.contains("book.xlsx#2"), "{text}");
    for n in 1..=2 {
        let out = tdy_in(dir.path(), &["fit", "d.tdy.sql", "--accept", &format!("book.xlsx#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let q = query(&t, "SELECT count(*) AS n, sum(all_workers) AS w FROM DS");
    assert!(q.contains("| 10 | 6044640 |"), "{q}");
}

/// A column confined to some blocks: the per-column comment names the sheet
/// block as `fit` names its member, `book.xlsx#i`, exactly as a text block
/// is `file#i`.
#[test]
fn a_column_confined_to_one_sheet_block_is_labelled_as_its_member() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_renumber.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let out = tdy_in(dir.path(), &["draft", "book.xlsx"]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}{}", String::from_utf8_lossy(&out.stderr));
    assert!(draft.lines().any(|l| l.contains("menge") && l.contains("only in book.xlsx#1")), "{draft}");
    assert!(draft.lines().any(|l| l.contains("betrag") && l.contains("only in book.xlsx#2, book.xlsx#3")), "{draft}");
}

/// A workbook with several sheets: `fit` makes a sheet a member through its
/// blocks only when exactly one passes and nothing table-shaped is left
/// over (sheet expansion asks nobody), so a draft declared from the blocks
/// of such a sheet fits none of them — the corpus sweep's ttb and
/// occupational-health workbooks, refused. Draft therefore drafts such a
/// sheet whole, as before, and says why; the unedited draft fits.
fn several_sheets_draft_whole(name: &str) -> String {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture(name), dir.path().join("book.xlsx")).unwrap();
    let out = tdy_in(dir.path(), &["draft", "book.xlsx"]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(dir.path().join("d.tdy.sql"), &draft).unwrap();
    let out = tdy_in(dir.path(), &["fit", "d.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{draft}{text}{}", String::from_utf8_lossy(&out.stderr));
    draft
}

#[test]
fn a_footnoted_sheet_of_several_is_drafted_whole() {
    let draft = several_sheets_draft_whole("regions_footnoted_sheets.xlsx");
    assert!(draft.contains("book.xlsx#Premise: drafted whole"), "{draft}");
}

#[test]
fn a_stacked_sheet_of_several_is_drafted_whole() {
    let draft = several_sheets_draft_whole("regions_three_sheets.xlsx");
    assert!(draft.contains("book.xlsx#Q1: drafted whole"), "{draft}");
}

/// A body whose own first row was promoted and reads like data, under a run
/// of a title line and a header: a draft does not adopt over it, so it is no
/// table a draft can declare from, and the file is drafted whole, saying
/// why. `fit` still adopts the run against that by-name draft — over a
/// promoted header, so the member waits on a person, and after `--accept`
/// `Region | 2024` is a row.
#[test]
fn a_year_headed_body_under_a_title_and_header_run_is_drafted_whole() {
    let (d, t) = pile("Table 1. Sales by canton\nKanton;Betrag\n\nRegion;2024\nBern;100\nZug;200\nUri;300\n", "");
    let out = tdy_in(d.path(), &["draft", "report.csv"]);
    let draft = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{draft}");
    assert!(
        draft.contains("report.csv: block 1's first row reads like data; drafted whole — a by-name target can still bind it through its header run"),
        "{draft}"
    );
    assert!(draft.contains("matches = 'Kanton'") && draft.contains("matches = 'Betrag'"), "{draft}");
    std::fs::write(&t, &draft).unwrap();
    waits_then_reads(
        &t,
        "REVIEW: row 4 (`Region | 2024`) is read as data under the header adopted from lines 1–2 — accept only if that row is data, not this table's header",
        "betrag",
        "2624 ",
    );
}

/// Title lines padded to the table's width (`Table 1. …;;`, as Excel writes
/// a sheet as CSV) are title lines in text exactly as on the sheet: each
/// block's run of two titles and a header is adopted, all three tables bind
/// by name, and each is a region member waiting on a person — the three
/// members a sheet laid out this way gives. It was a loud whole-file GAP
/// while the text sniffer skipped only one-field title lines.
#[test]
fn padded_title_lines_in_text_are_skipped_like_a_sheet_s() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_padded_titles.csv"), dir.path().join("report.csv")).unwrap();
    let t = dir.path().join("w.tdy.sql");
    std::fs::write(
        &t,
        "CREATE TABLE w (state TEXT NOT NULL OPTIONS(matches='State'), all_workers BIGINT NOT NULL OPTIONS(matches='All workers'), \
         actors BIGINT NOT NULL OPTIONS(matches='Actors')) WITH (files = 'report.csv', provenance = 'true');",
    )
    .unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    for n in 1..=3 {
        assert!(text.contains(&format!("REVIEW: table {n} of 3 in this file, split at blank rows")), "{text}");
    }
    assert!(!text.contains("report.csv#4"), "the title runs are not members: {text}");
    assert_eq!(text.matches("state<-\"State\"").count(), 3, "bound by name: {text}");
    assert!(!text.contains("is read as data"), "{text}");
    for n in 1..=3 {
        let out = tdy(&["fit", t.to_str().unwrap(), "--accept", &format!("report.csv#{n}")]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let q = query(&t, "SELECT _member, count(*) AS n, sum(all_workers) AS w, sum(actors) AS a FROM DS GROUP BY 1 ORDER BY 1");
    for (n, w) in [(1, 300), (2, 600), (3, 900)] {
        assert!(q.contains(&format!("| report.csv#{n} | 3 | {w} | 6 ")), "{q}");
    }
}

const UMSATZ_TARGET: &str = "CREATE TABLE t (datum DATE NOT NULL, region TEXT NOT NULL, \
                             betrag DECIMAL(10,2) NOT NULL) WITH (files = 'book.xlsx');";

/// A workbook of three sheets whose one table sits over a recap block: read
/// whole the recap is no date, read as its block the recap is a table-shaped
/// run nothing reads — a person's question. No sheet fits outright, and the
/// workbook used to be refused with a gap report and nothing to accept (the
/// corpus's `ttb_brewery_state`). The one sheet that asks is read, and the
/// member waits on that question.
#[test]
fn the_one_sheet_whose_table_needs_a_ruling_is_read_with_its_review() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_review_sheet.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = dir.path().join("t.tdy.sql");
    std::fs::write(&t, UMSATZ_TARGET).unwrap();
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("REVIEW"), "{text}");
    assert!(text.contains("the only table that passes the gates is on sheet \"Umsatz\", one of 3 sheets"), "{text}");
    assert!(text.contains("REVIEW: a run of 2 line(s) at lines 6–7 was not read"), "{text}");

    // Unaccepted, the dataset is refused.
    let sql = format!("SELECT count(*) FROM dataset('{}')", t.display());
    let q = tdy(&["query", &sql]);
    assert!(!q.status.success(), "{}", String::from_utf8_lossy(&q.stdout));

    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql", "--accept", "book.xlsx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q = query(&t, "SELECT count(*) AS n, sum(betrag) AS s FROM DS");
    assert!(q.contains("| 3 | 600.00 |"), "{q}");
}

/// Two such sheets: nothing says which is meant, so neither is read — and
/// the refusal says that tables were found, and where.
#[test]
fn two_sheets_that_each_need_a_ruling_are_refused_by_name() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_review_two_sheets.xlsx"), dir.path().join("book.xlsx")).unwrap();
    std::fs::write(dir.path().join("t.tdy.sql"), UMSATZ_TARGET).unwrap();
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("GAP"), "{text}");
    assert!(
        text.contains("no sheet fits outright, and sheet \"Umsatz 2024\" and sheet \"Umsatz 2025\" each hold a table"),
        "{text}"
    );
    assert!(!dir.path().join("t.tdy.lock").exists());
}

/// A positional target binds a headerless block by position alone, so a
/// sheet is never read on a block's say-so under one: the workbook is
/// refused as before.
#[test]
fn a_positional_target_reads_no_sheet_on_a_block_that_asks() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_review_sheet.xlsx"), dir.path().join("book.xlsx")).unwrap();
    std::fs::write(
        dir.path().join("t.tdy.sql"),
        "CREATE TABLE t (col_1 DATE NOT NULL, col_2 TEXT NOT NULL, col_3 DECIMAL(10,2) NOT NULL) \
         WITH (files = 'book.xlsx');",
    )
    .unwrap();
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(!text.contains("the only table that passes the gates"), "{text}");
}

fn umsatz_sheet_target(dir: &Path, sheet: &str) -> PathBuf {
    let t = dir.join("t.tdy.sql");
    std::fs::write(&t, UMSATZ_TARGET.replace("files = 'book.xlsx'", &format!("files = 'book.xlsx', sheet = '{sheet}'")))
        .unwrap();
    t
}

/// The declaration that settles two sheets that each need a ruling: `sheet`
/// names the one read. The other is not a candidate, and the member asks
/// only its own sheet's question.
#[test]
fn a_declared_sheet_is_the_one_read() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_review_two_sheets.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = umsatz_sheet_target(dir.path(), "Umsatz 2025");
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("book.xlsx ") && !text.contains("book.xlsx#"), "one plain member: {text}");
    assert!(text.contains("REVIEW: a run of 2 line(s) at lines 6–7 was not read"), "{text}");
    assert!(!text.contains("no sheet fits outright"), "{text}");
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql", "--accept", "book.xlsx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q = query(&t, "SELECT count(*) AS n, sum(betrag) AS s FROM DS");
    assert!(q.contains("| 3 | 1200.00 |"), "{q}");

    // Naming the other sheet is another dataset: the old plan is not reused.
    let t = umsatz_sheet_target(dir.path(), "Umsatz 2024");
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql", "--accept", "book.xlsx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q = query(&t, "SELECT count(*) AS n, sum(betrag) AS s FROM DS");
    assert!(q.contains("| 3 | 600.00 |"), "{q}");
}

/// A workbook with no sheet of the declared name is refused, naming the
/// sheets it has — also a one-sheet workbook, whose sheet would otherwise
/// be read without anyone having named it.
#[test]
fn a_workbook_without_the_declared_sheet_is_refused_naming_its_sheets() {
    for (fx, sheets) in [
        ("regions_review_two_sheets.xlsx", "\"Umsatz 2024\", \"Umsatz 2025\""),
        ("regions_three.xlsx", ""),
    ] {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::copy(fixture(fx), dir.path().join("book.xlsx")).unwrap();
        umsatz_sheet_target(dir.path(), "Umsatz");
        let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!out.status.success(), "{fx}: {text}");
        assert!(text.contains("declares sheet = 'Umsatz', and book.xlsx has no sheet by that name"), "{fx}: {text}");
        assert!(text.contains(sheets), "{fx}: {text}");
        assert!(!text.contains("book.xlsx#"), "{fx}: no block stands in: {text}");
    }
}

/// Two sheets that both fit outright become two members; with `sheet`
/// declared, one plain member reads that sheet and the other is not listed.
#[test]
fn a_declared_sheet_stops_sheet_expansion() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_banner.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = banner_target(dir.path(), "*.xlsx");
    let sql = std::fs::read_to_string(&t).unwrap();
    std::fs::write(&t, sql.replace("provenance = 'true'", "provenance = 'true', sheet = 'Bottles'")).unwrap();
    let out = tdy(&["fit", t.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("book.xlsx#"), "{text}");
    let q = query(&t, "SELECT _member, count(*) AS n, sum(y2008) AS a FROM DS GROUP BY 1");
    assert!(q.contains("| book.xlsx | 5 | 3000 |"), "{q}");
}

/// The declaration is enforced: a sidecar edited to read the other sheet is
/// refused by the query (an edit after acceptance), and marked hand-written
/// it contradicts the target at the fit.
#[test]
fn a_sidecar_reading_another_sheet_than_declared_contradicts() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::copy(fixture("regions_review_two_sheets.xlsx"), dir.path().join("book.xlsx")).unwrap();
    let t = umsatz_sheet_target(dir.path(), "Umsatz 2025");
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql", "--accept", "book.xlsx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let sc = dir.path().join("book.xlsx.tdy.toml");
    let text = std::fs::read_to_string(&sc).unwrap();
    assert!(text.contains("sheet_name = \"Umsatz 2025\""), "{text}");
    std::fs::write(&sc, text.replace("sheet_name = \"Umsatz 2025\"", "sheet_name = \"Umsatz 2024\"")).unwrap();

    let sql = format!("SELECT sum(betrag) FROM dataset('{}')", t.display());
    let q = tdy(&["query", &sql]);
    assert!(!q.status.success(), "{}", String::from_utf8_lossy(&q.stdout));

    // Marked hand-written, the fit proves it and says the same.
    let text = std::fs::read_to_string(&sc).unwrap();
    std::fs::write(&sc, text.replace("method = \"heuristic\"", "method = \"manual\"")).unwrap();
    let out = tdy_in(dir.path(), &["validate", "book.xlsx", "--stamp"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("CONTRADICTS") && text.contains("declares sheet = 'Umsatz 2025'"), "{text}");
}

fn notes_under_pile(dir: &Path, ext: &str, columns: &str) -> PathBuf {
    std::fs::copy(fixture(&format!("regions_notes_under.{ext}")), dir.join(format!("u.{ext}"))).unwrap();
    let t = dir.join("t.tdy.sql");
    std::fs::write(&t, format!("CREATE TABLE t ({columns}) WITH (files = 'u.{ext}');")).unwrap();
    t
}

/// Notes directly under the table, no blank row between: the split has
/// nothing to split at, and `Quelle: Buchhaltung` is no date. The trailing
/// run of one-cell rows is cut from the first one the plan cannot read, with
/// a note — and the row above it that holds only its date stays a row.
#[test]
fn notes_directly_under_the_table_are_not_read() {
    for ext in ["csv", "xlsx"] {
        let dir = tempfile::TempDir::new().unwrap();
        let t = notes_under_pile(dir.path(), ext, "datum DATE NOT NULL, region TEXT, betrag DECIMAL(10,2)");
        let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{ext}: {text}{}", String::from_utf8_lossy(&out.stderr));
        assert!(!text.contains("REVIEW"), "{ext}: {text}");
        assert!(
            text.contains(
                "note: notes under the table: the last 2 row(s) hold one cell each, and the first of them \
                 (\"Quelle: Buchhaltung\") is in a row the plan cannot read"
            ),
            "{ext}: {text}"
        );
        let q = query(&t, "SELECT count(*) AS n, count(betrag) AS b, sum(betrag) AS s, max(datum) AS d FROM DS");
        assert!(q.contains("| 4 | 3 | 600.00 | 2025-01-26 |"), "{ext}: {q}");

        // The refit reuses the plan and still says what it does not read.
        let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("note: notes under the table"), "{ext}: {text}");
    }
}

/// The cut is a fallback for a plan that fails on values, never a cleaning
/// step: under a first column declared TEXT every line reads, so nothing is
/// cut and nothing is said to have been.
#[test]
fn a_frame_that_fits_as_it_stands_loses_no_trailing_row() {
    for ext in ["csv", "xlsx"] {
        let dir = tempfile::TempDir::new().unwrap();
        let t = notes_under_pile(dir.path(), ext, "datum TEXT NOT NULL, region TEXT, betrag DECIMAL(10,2)");
        let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{ext}: {text}{}", String::from_utf8_lossy(&out.stderr));
        assert!(!text.contains("notes under the table"), "{ext}: {text}");
        // Nothing is cut, and the report says which rows that leaves in the
        // data: the three one-cell rows, the date-only one first, since under
        // a TEXT column nothing tells it from the notes below it.
        assert!(!text.contains("REVIEW"), "{ext}: {text}");
        assert!(
            text.contains(
                "note: one-cell rows at the end are read as data: the last 3 row(s) hold one cell each \
                 (the first: \"26.01.2025\") and each is a record with NULL beside it"
            ),
            "{ext}: {text}"
        );
        assert!(text.contains("skip_rows (tail = 3)"), "{ext}: {text}");
        let q = query(&t, "SELECT count(*) AS n FROM DS");
        assert!(q.contains("| 6 |"), "{ext}: {q}");

        // The refit reuses the plan and still says so.
        let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("one-cell rows at the end are read as data"), "{ext} refit: {text}");
    }
}

/// The note is held to the shape a legend has. A last row holding only a
/// key that reads as its type is a record with its values missing, and a
/// table whose own rows hold one cell here and there has no legend to name.
#[test]
fn one_cell_rows_that_are_plainly_data_get_no_note() {
    // After the cut, the row that holds only its date ends the table.
    let dir = tempfile::TempDir::new().unwrap();
    notes_under_pile(dir.path(), "csv", "datum DATE NOT NULL, region TEXT, betrag DECIMAL(10,2)");
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("are read as data"), "{text}");

    // One-cell rows above the last run: a name with nothing beside it is
    // ordinary in this table.
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("u.csv"),
        "Name;Ort;Betrag\nMeier;Bern;10.00\nHuber;;\nKeller;Chur;20.00\nFrei;;\nGraf;;\n",
    )
    .unwrap();
    let t = dir.path().join("t.tdy.sql");
    std::fs::write(&t, "CREATE TABLE t (name TEXT NOT NULL, ort TEXT, betrag DECIMAL(10,2)) WITH (files = 'u.csv');")
        .unwrap();
    let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(!text.contains("are read as data"), "{text}");
    let q = query(&t, "SELECT count(*) AS n FROM DS");
    assert!(q.contains("| 5 |"), "{q}");
}

/// Cutting the notes cures only the notes. A column that fails above them
/// (amounts with decimals under BIGINT) leaves the file refused, and the
/// report is the uncut frame's.
#[test]
fn a_failure_above_the_notes_is_still_a_refusal() {
    for ext in ["csv", "xlsx"] {
        let dir = tempfile::TempDir::new().unwrap();
        notes_under_pile(dir.path(), ext, "datum DATE NOT NULL, region TEXT, betrag BIGINT");
        let out = tdy_in(dir.path(), &["fit", "t.tdy.sql"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!out.status.success(), "{ext}: {text}");
        assert!(text.contains("GAP") && text.contains("`betrag` (BIGINT)"), "{ext}: {text}");
        assert!(!text.contains("notes under the table"), "{ext}: {text}");
        assert!(!dir.path().join("t.tdy.lock").exists());
    }
}

/// A blank physical line inside a quoted cell is part of the cell, not a
/// boundary between tables. From the paired study (tidytuesday 2020-05-26,
/// `all_drinks.csv`): a recipe's instructions held an empty line, the split
/// took it for the end of a table, and accepting the review it asked would
/// have dropped 154 of 546 drinks.
#[test]
fn a_blank_line_inside_a_quoted_cell_is_not_a_boundary() {
    let d = tempfile::TempDir::new().unwrap();
    let mut csv = String::from("id,name,how\n");
    for i in 1..=4 {
        csv.push_str(&format!("{i},drink {i},stir\n"));
    }
    csv.push_str("5,drink 5,\"shake hard\n\nthen strain\"\n");
    for i in 6..=9 {
        csv.push_str(&format!("{i},drink {i},stir\n"));
    }
    let f = d.path().join("u.csv");
    std::fs::write(&f, &csv).unwrap();
    let regions = tdy::engine::regions_of(&f, None, tdy::config::Limits::default()).unwrap();
    assert!(regions.windows.is_empty() && regions.dropped.is_empty(), "one run, nothing to split: {regions:?}");
    std::fs::write(
        d.path().join("t.tdy.sql"),
        "CREATE TABLE t (id BIGINT NOT NULL, name TEXT, how TEXT) WITH (files = 'u.csv');",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tdy"))
        .args(["fit", "t.tdy.sql"])
        .current_dir(d.path())
        .env("TDY_BACKEND", "none")
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && !text.contains("REVIEW") && !text.contains("was not read"), "{text}");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tdy"))
        .args(["query", "SELECT count(*) AS n, max(id) AS m FROM dataset('t.tdy.sql')", "--format", "csv"])
        .current_dir(d.path())
        .env("TDY_BACKEND", "none")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "n,m\n9,9");

    // The control: the same rows with the blank line outside any quote are
    // two blocks, as before.
    let stacked = csv.replace("\"shake hard\n\nthen strain\"\n", "shake\n\n");
    std::fs::write(&f, stacked).unwrap();
    let regions = tdy::engine::regions_of(&f, None, tdy::config::Limits::default()).unwrap();
    assert_eq!(regions.windows.len(), 2, "{regions:?}");
}

/// A header cut off by a blank row is adopted when it is as wide as the
/// block's widest row, not only its first: the first record below may lack a
/// value. The paired study's loans workbook `PCA_Report_FY18Q1.xls` was
/// refused as headerless (`col_1 … col_8`) for one empty `Added` cell, while
/// its neighbour, laid out identically, fit. (A text file of this layout is
/// refused for another reason, before and after: its band row.)
#[test]
fn a_cut_off_header_is_adopted_over_a_first_record_with_an_empty_cell() {
    let d = tempfile::TempDir::new().unwrap();
    let name = "regions_header_short_first_row.xlsx";
    std::fs::copy(fixture(name), d.path().join(name)).unwrap();
    std::fs::write(
        d.path().join("t.tdy.sql"),
        format!("CREATE TABLE t (agency TEXT NOT NULL, start BIGINT, added BIGINT, total BIGINT) WITH (files = '{name}');"),
    )
    .unwrap();
    let out = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && !text.contains("REVIEW"), "{text}");
    assert!(text.contains("agency<-\"Agency\"") && text.contains("dropped a trailing summary row"), "{text}");
    let out = tdy_in(
        d.path(),
        &["query", "SELECT count(*) AS n, sum(total) AS t, count(added) AS a FROM dataset('t.tdy.sql')", "--format", "csv"],
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "n,t,a\n4,108,3");
}
