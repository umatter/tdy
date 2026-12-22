---
paths:
  - "src/{engine,stream,spec,sample,sniff,provider,fileio,xlguard}.rs"
  - "tests/{streaming,formats}.rs"
---

# Extraction, the two executors, sampling and limits

**The shape slice is in (2026-09-06).** `docs/design/2026-09-06-shape-slice.md`
is the design and the record of where it was wrong. Seven operators closed the
operator catalogue's tier-1 gaps: `split_column` (delimiter, character
positions or a regex's capture groups — total by construction, since it stops
after `into.len()` parts, and short values are an error unless `on_short =
"null"` declares the tail optional), `transpose` (no options, before
`promote_header`, refused on a truncated table because every unread row would
have been a *column*), `source_name` (a column read off the file's own path —
derived rather than told, so no review gate), `WITH (provenance = 'true')` on a
target (`_member` and `_row`, opt-in and part of `target_hash`), a per-column
JSON `pointer`, `epoch` scales, and `fill_down`'s `direction`. None of them is
ever inferred; `transpose`'s reason is the sharpest — its signature is shared
exactly with a wide report that wants `unpivot`, so the sniffer notes the shape
and names both.

**Compressed inputs are in** (2026-09-07, option B of `docs/design/2026-09-06-compressed-inputs.md`).
`fileio::materialize(path, ceiling)` decompresses gzip, zstd, bzip2 or xz — by magic bytes, never
extension — into a process-lifetime cache (`$TMPDIR/tdy-<pid>/<blake3>/<inner name>`, one copy
per file, removed by `fileio::clear_cache()` at every binary's exit), bounded by
`[limits].max_decompressed_bytes` (default = `max_file_bytes`) *before* the copy exists. Every
byte reader goes through it — `read_all`, `read_head_tail`, `stream::open_input`, and
`engine::open_workbook` (the one door to calamine, `xlguard::preflight` inside it) — so sampling,
both executors and drift see a real file with byte offsets. lz4 and zip stay refused by name.
The sidecar fingerprints the **compressed** bytes and records `compressed = "gzip"`; the format
guess strips the compression extension. The four decoders were already in the tree via `zip`,
so the direct dependencies cost no compilation. The fixture family is `16_compressed.py`.
The page's earlier deferral text follows for the record:
a `.gz` has no byte offsets, so `sample::build`'s head+tail sampling has no
meaning — the file is now *refused* by magic bytes rather than read as mojibake;
the check is inside `fileio`'s two readers and the streaming opener, not at call
sites, because the first cut at call sites missed the executor that actually runs.

- **`ExtractOpts` bounds the work.** With `max_rows` set, `read_text` reads at most a 4 MiB
  prefix and drops the torn last line, so `preview`/`dry_run`/the sniffer's probe cost the
  same on a 2 GB file as on a 2 MB one. `preview` caps *output* rows, not extracted rows —
  capping extraction meant a ten-row preview of a file with a twelve-line title block had
  nothing left to promote a header from. A capped table sets `truncated`, and anything
  reasoning about the *end* of the data must not trust it — that is why `SkipRows{tail}` is
  skipped on a truncated table, and why Excel sniffing deliberately does *not* cap (calamine
  materializes the sheet anyway, and the last row is where "Total" lives). **A JSON document
  is parsed whole even under a cap, like a workbook** (`engine::read_json_document`, used by
  `extract_json` for `lines = false`, `extract_json_record`, and every sniffer/draft reader
  of a document): a prefix of one is malformed JSON, and the cap applies to the parsed
  records instead, setting `truncated` when it cut any. `[limits].max_file_bytes` bounds the
  read and `max_decompressed_bytes` a compressed document's decompression (`fileio::read_all`
  takes both, and checks each where it means something), and a document over either is
  refused by name in the probe as in the query. NDJSON
  keeps the prefix and the torn-line drop, its records being lines.
- **Engine pipeline order matters:** extract (all strings) → transforms in spec order →
  projection + typed cast last. Rectangularization is lazy so `skip_rows` can remove title
  rows before the ragged policy applies. `promote_header` fills right only on rows *above*
  the last header row. A sheet's blank body rows are skipped where the framing ends
  (`engine::apply_spec_transforms`, just past the *last* `transpose`/`skip_rows`/`promote_header`
  in the spec, wherever it sits) — kept, they were all-NULL records `count(*)` counted, 12 for
  the ten states of `regions_statetable.xlsx`. Not at extraction, and not at the end of the
  leading run either: every row count a spec states (a title block's `skip_rows`, a tail placed
  after a `drop_rows_matching`) was written against rows that included the blanks, and the
  first cut, which skipped them after the leading run, made such a tail eat a data row in
  silence (`tests/regression.rs::a_skip_rows_tail_after_a_body_transform_counts_the_blank_row`).
  A body transform before that last framing transform still sees blank rows, as on main —
  except `fill_down`, which leaves a sheet's all-blank row blank (the carry runs on past it)
  so the drop point still removes it, rather than filling it into a label-only record.

- **Bounded I/O lives in `fileio`**: head/tail sampling by seek, streaming blake3, atomic
  sidecar writes (temp + rename).
- **Two providers, chosen by size.** Under `LAZY_ABOVE_BYTES` (64 MB, `TDY_LAZY_ABOVE_BYTES`)
  `messy()` parses once into a cached `MemTable` — right when a query names the file twice.
  Over it, a `StreamingTable` whose `SpecPartition` runs the parse on a blocking task and
  feeds batches through a **bounded** channel (capacity 2); the bound is the whole point, as
  it is what makes memory O(batch) instead of O(file). Two things there are load-bearing and
  easy to break: a producer error must reach the consumer as an error — swallowing it would
  return the rows read so far and look like a short file, the exact silent-wrong-answer this
  project exists to prevent — and a closed receiver (a `LIMIT`) must end the parse quietly
  rather than report failure. `engine::schema_of` gives DataFusion the schema before any
  batch exists, derived by building each column over *zero* rows so it cannot drift from the
  code that types real data.
- **`stream` is the executor for text formats; `engine` is the fallback and the reference.**
  It is plumbing only — where an answer could differ (`promote_header_recording`,
  `build_column_at`) it calls the same function `engine` calls, deliberately, so the two
  cannot drift. It covers delimited, `lines`, `fixed_width` and NDJSON — everything whose rows are
  independent — behind a `Source` enum; Excel and a JSON *array* cannot stream, since each
  is one document with no records until it is parsed whole. NDJSON's header is the union of
  every record's keys, so `discover_ndjson` makes a real pass rather than guessing from a
  prefix: a key appearing only in the last record still has to become a column. It accepts only
  `[skip_rows]? [promote_header]? (drop_rows_matching | fill_down | remove_empty)* [unpivot]?`;
  `can_stream` returns false for anything else and the caller falls back, so an unusual spec
  is never *refused*, only executed the old way. `TDY_NO_STREAM=1` forces `engine` — that is
  `stream::enabled()`, kept separate from `can_stream()` so turning streaming off cannot make
  the shape predicate lie.

  Row-local ops run in **spec order** (`RowOp`), not a fixed one: fill-then-drop propagates a
  subtotal label into the rows beneath it and drop-then-fill does not, and
  `tests/streaming.rs` pins that both executors fall into that identically.

  A second pass is needed only when the width must be discovered (delimited, because
  `promote_header` rectangularises first, so the header's width — hence the column names —
  depends on the widest row in the file) or when a `skip_rows` tail makes the row count
  matter; a log with neither is read once. Counting goes through `next_width`, which returns
  an arity without building a row — materialising a `Vec<String>` per row just to drop it
  cost ~100 MB resident on a 3M-row file.

  `Source` owns a `BufRead`, not a borrowed `&str`, and that is what removed the last term
  proportional to the file. `open_input` streams raw bytes when the encoding is UTF-8; when a
  spec leaves `encoding` unset — which sniffing does deliberately, since an ASCII-only
  *sample* proves nothing about the rest (`enc_late_1252_byte.csv`) — `streamable_as_utf8`
  answers the same question `decode_owned` would, incrementally, in a fixed buffer. Three
  traps, all of which bit during the work: the whole-file decoder strips a BOM, so the
  streaming reader must too; it *replaces* invalid sequences rather than erroring, so the
  delimited source reads `ByteRecord`s and applies `from_utf8_lossy` instead of letting the
  csv crate reject them; and the counting source and body source must be opened **in
  sequence, never both at once** — holding both kept two decoded copies alive and took a
  987 MB CSV to 2 GB.

  Batches are bounded by `BATCH_CELLS`, not `BATCH_ROWS` — a row is as wide as the file, so
  65,536 rows of a 1,000-column file is 65 million strings, and a 134 MB fixture measured at
  4.2 GB until this was fixed. Width was the one dimension nothing bounded. Up to 16 columns
  the two work out the same, so the common case kept exactly the batches it had.

- **Types are verified against the whole file, not sampled.** `sniff::verify_types` runs
  `stream::verify` and widens any column whose guess does not hold, naming the offending
  values and how many of how many. Four real files from `corpus/` used to die mid-query on
  this (see `testdata/gen/12_late_surprises.py` for the reductions); erroring was correct but
  avoidable. `verify` has a fast path — run the real spec, and only if it fails pay for the
  raw-text analysis that finds *every* bad column — and projects away Utf8 columns, which
  cannot fail. Together those took a 141 MB sniff from 16 s to 5.9 s; `--quick` skips it and
  records that in the sidecar. This is affordable only because extraction streams.
  A byte-identical repeated header is dropped automatically (provably not data); a merely
  similar one is reported and kept, because dropping rows that fail to parse is the silent
  data loss the whole design refuses.
- **`xlguard` bounds a spreadsheet before it is read.** Every other limit is checked against a
  table that already exists — fine for text, useless for a format whose size is a *claim*: a
  899-byte `.ods` was measured at 4.8 GB and SIGABRT, which is the one failure mode the design
  forbids. `preflight()` runs *before* `open_workbook_auto` because calamine's Ods reader
  parses content.xml eagerly (opening it is already the allocation); xlsx/xlsm are lazy per
  sheet, so their check rides on `XlsxCellReader::dimensions()` inside
  `engine::checked_worksheet_range`, which every workbook-touching path must go through —
  `extract_excel`, `excel_sheet_shapes` *and* `sample::build_excel_sample` (that last one was
  missed on the first pass and left the whole sniff path exposed). `xls` is bounded by BIFF8's
  16-bit indices, `xlsb` only by the zip-expansion check. The scan counts cells carrying a
  *value*: LibreOffice pads every sheet to the full grid, so counting the claim refuses
  ordinary files — `declared_size_ods_padded_like_libreoffice.ods` is the control that keeps
  that honest. `max_cells` is calibrated from measured cost (~122 B/cell spreadsheet,
  ~46 B/cell delimited), not chosen.

**The "width" cost was encoding detection, and it is fixed.** `lemur_data.csv` (82k rows,
54 columns, 22 MB) read at ~0.55M cells/s while the same-shape synthetic read at 3M, and
the difference was one latin-1 `ö` at byte 7432: not valid UTF-8, no declared encoding, so
`detect_encoding` fed all 22 MB to chardetng (~0.15 s/MB) — twice on the streaming path
(count pass + body pass). `sample::evidence_windows` now feeds the detector bounded windows
around the non-ASCII bytes instead (the ASCII in between tells it nothing): 8.6 s → 0.96 s,
with every `enc_*` fixture detecting identically. If a file is mysteriously slow, check
whether it is barely-non-UTF-8 before blaming the parser.

Peak RSS no longer follows the size of a text file at all — `stream` holds one batch, not the
rows and not the decoded text. It is still ~8x for the formats that cannot stream (Excel,
JSON), which is what `[limits]` is calibrated against. If you change extraction, re-measure
with `/usr/bin/time -f "wall %es peak_rss %MkB"` and on a file large enough to tell the
difference: everything under 64 MB takes the cached path and will not show it.

Timings and peak memory are in `docs/design/2026-12-17-measurements.md`.
