# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

`tdy` — a Rust CLI that runs stock DataFusion SQL over messy files (`messy('file.xlsx')`)
by keeping all structural cleaning in a per-file **sidecar** (`<file>.tdy.toml`) holding a
`ParseSpec`. README.md documents the user-facing spec language and CLI; this file covers
what you need to change the code.

## Commands

```bash
cargo build --release
cargo test --workspace --lib --tests     # 1260 tests (skips doc-tests; see note below)
cargo test --test regression            # one suite
cargo test german_decimal_comma         # one test by name
cargo test --test adversarial           # ~120s: sweeps every fixture for panics/hangs
python3 gen_fixtures.py                 # regenerate all fixtures (openpyxl + xlwt)
python3 gen_fixtures.py 04 --list       # one generator / list them
cargo run -- sniff testdata/umsatz.xlsx --no-llm
cargo run -- validate <file> --stamp    # re-fingerprint a hand-edited sidecar
cargo run -- schema                     # JSON Schema derived from spec.rs

# The inference tier, against a real model (costs money; never runs in CI):
OPENROUTER_API_KEY=... TDY_LIVE_MODEL=google/gemini-2.5-flash \
  cargo test --test live_backend -- --nocapture
```

Every test runs with `backend = none`; nothing needs a network or a model.
**Formatting is not gated and the tree has never been through rustfmt** — do not run
`cargo fmt` on files you touch, or the change drowns in a mechanical reformat.
**CI runs `cargo clippy --locked --workspace --all-targets -- -D warnings`**; run it locally before pushing (clippy
is installed here through rustup; it was not until late 2026). The one that has
actually bitten: `too_many_arguments` fires at 8, and `src/engine.rs::extract_delimited`
carries an explicit `#[allow]` for it. Group parameters into a context struct rather than
adding the allow — that is what `fit::Ctx` is.
CI also runs `cargo deny check advisories bans sources` (config in `deny.toml`; licenses
deliberately ungated — the reasoning is in that file). A new RUSTSEC advisory therefore
turns CI red: fix it by upgrading the crate, and keep tdy's direct `zip`/`quick-xml` pins
matching calamine's own so the tree builds one copy of each. `deny.toml` documents five
ignores, each with its reason — `paste`, `chrono`, `chrono-tz` and `humantime` (unmaintained,
nothing to upgrade to) and `thrift` (a protocol Parquet does not use); re-check them when
datafusion or calamine is upgraded.

On this machine plain `cargo test` ends with a spurious doc-test failure (`rustdoc` cannot
load `libLLVM.so...` — a toolchain install issue, not code); `--lib --tests` avoids it.
Rust ≥ 1.89 (DataFusion 46), a floor set by calamine 0.40 — 0.39 is the first line patched for
RUSTSEC-2026-0628 and the first to need 1.89; reqwest → url → icu_* alone would allow 1.88 —
checked in CI (zip 9 is still locked at 9.7.x). `[profile.dev] debug = false` is deliberate (slow builds) —
flip it locally when you need a debugger, don't commit it.

## Where this is going

`docs/design/2026-08-30-target-schema.md` is the agreed direction: you declare the dataset you
want in SQL DDL, point tdy at a pile of messy heterogeneous files, and it plans each file onto
that target by composing operators that already exist — proving `engine::schema_of(spec)`
equals the declared Arrow schema *before* reading a byte. It inverts today's inference
(file -> spec becomes target+file -> spec) and it makes the safety property stronger, because
a declared shape is mechanically provable in a way "did the head parse?" never was. Read it
before adding anything to `spec.rs`, `sniff.rs` or `provider.rs` — several of its slices land
there, and its section 3 records which review recommendations were overruled and why.
`*-review.md` beside it is the long-form design review it came from.

**Slice 1 is in.** `src/target.rs` parses the SQL DDL (via DataFusion's re-exported
`sqlparser`, so the type vocabulary is SQL's and costs no dependency); `src/conform.rs`
proves a spec lands on it by comparing `engine::schema_of(spec)` to `Target::arrow_schema()`
field for field, with no I/O; `tdy check <TARGET> --against <FILE>` is the CI gate.
`tests/conform.rs` carries the assertion the whole layer rests on — that `schema_of` is the
schema execution really produces — swept over 84 fixtures on **both** executors, because a
gate that can disagree with the executor is worse than no gate.

A target holds its columns as **Arrow** types, not `DType`, and that is load-bearing:
`DType::Date` carries a per-file strftime format, so comparing `DType`s would force a target
to pin one, and twelve exports with twelve date formats could never land on one column.

The layer's stance, learned the hard way from its own review: **anything a target declares
that tdy would not enforce is refused, not widened** — `SMALLINT`, `VARCHAR(n)`,
`TIMESTAMP(3)`, table-level constraints, a second statement in the file, an option set twice.
Unquoted identifiers fold to lowercase as SQL folds them (and as `sniff::sanitize` does), or a
target written the natural way could never match a column tdy produces. A zoned timestamp is
declarable via `WITH (timezone = '+02:00')`, because the offset is part of the Arrow type and
a spec carrying one would otherwise be unable to conform to anything a target can say.

**Slice 2 is in.** `src/fit.rs` is the inversion itself: `sniff` reads a file and emits
whatever columns fall out; `fit` is handed the columns you want and finds, per column, a
source that produces them — or a `Gap` saying why not. It reuses the sniffer for the *frame*
(delimiter, encoding, sheet, title rows, header rows — facts about the file) and throws away
only its columns. Types are **checked, not inferred**: the target already said what it wants,
so each candidate is built with `engine::build_column_at`, the executor's own function, and
one that type-checks here cannot fail differently there.

Two rules in there are load-bearing and were both got wrong first:

- **Match against `RawTable::header_origin`, not `header`.** `dedupe_names` renames the second
  `Betrag` to `Betrag_2` so a spec can address it; matching on that would find exactly one
  candidate and bind it silently, when the file has two columns by that name and does not say
  which is meant. `header_origin` keeps the file's own spelling so the collision stays visible.
- **`date_order` resolves a conflict; it does not prune candidates.** Pruning threw away
  `%Y-%m-%d` on a dataset declared `dmy` and made an ordinary ISO export unfittable, though an
  ISO date could never be confused with a day-first one. Ambiguity is detected exactly — two
  formats conflict only if they **disagree on a value in this file** — and only then does the
  declared order choose.

The corpus is `testdata/drifting_exports/`: nine files fit, three are refused, and
`tests/fit.rs` asserts the total (57'340.00 over 36 rows), because a planner that bound the
wrong column would still conform and still execute.

**Slice 3 is in.** `src/lockfile.rs` records what the globs resolved to (members, hashes) and
computes `drift`; `src/dataset.rs` is the `dataset('t.tdy.sql')` provider. Two things there
are the whole point:

- **Membership comes from the lock; `dataset()` never expands a glob.** A glob at query time
  makes the answer depend on the directory, so the same query returns a different number the
  morning after an export lands, with nothing to diff. New/edited/removed member and a changed
  declaration are all *drift*: the query fails naming the file, and `tdy fit` settles it.
- **`target_hash` fingerprints meaning, not bytes** — name, columns, types, nullability,
  matches, options. A comment edit must not void twelve proofs, or people learn to ignore the
  invalidation.

`tdy fit <TARGET>` with no file fits every member and writes the lock — **only if all of them
fit**. A partial lock would make "a dataset silently missing a month" the default outcome of a
bad afternoon.

A member is named relative to the target however its glob is spelled: `lockfile::member_dir`
rewrites an absolute or `./` glob directory that lies inside the target's directory (a plain
`exports/` keeps its spelling), and `--accept`/`.accept` name the argument the same way
(`member::relative_to_target`) before resolving it. An absolute glob used to make the lock's
members absolute paths, and `--accept` could then name them by neither spelling. `tdy draft`
writes a glob relative to the current directory (the MCP server's: its root) only when the
files are in it or below it, and absolute otherwise: a `..` ladder up to a shared `/tmp` was
relative to where the draft ran and named no file from a target written elsewhere.
A lock written before this, holding absolute member paths, is drift once: `dataset()` refuses
it, naming each member as not in the lock, and the next fit re-plans the members under their
relative names and asks for their acceptances again.

The union is one partition read in lock order: conformance already proved every member has an
identical schema, so it is a concatenation with nothing to coerce (an ordinary `UNION ALL`
would let DataFusion widen Int64+Utf8 to Utf8 in silence), and a single partition keeps row
order deterministic for `--frozen`. A member's sidecar is re-proved against the target on
every query, because a sidecar is hand-editable and that check costs no I/O.

**Slice 4 is in.** `ValueParsing::decimal_shift` moves the decimal point on the *digit string*
(`engine::shift_decimal_point`) — never `* 0.01`, because the only reason it exists is money
and a float would reintroduce the error `decimal` was chosen to avoid. `validate()` refuses it
on non-numeric columns and refuses a positive shift on an integer one (it would produce a
fraction the column cannot hold).

It is never inferred. The planner refuses the Rappen file; a human writes that spec by hand in
the sidecar and marks it `method = "manual"`, which `tdy fit` then leaves alone — but still
proves, with conformance and a dry run, exactly as it proves a planned one.

**The review gate** is the sharpest line here: `fit::review_reasons` finds steps whose
acceptance rests on a *judgement* rather than a proof, `Member { review, accepted }` records
them, and `dataset()` refuses an unaccepted one. Everything the planner does is mechanically
checked and none of it can establish that a column of integers is francs rather than Rappen.
An acceptance carries over while the member's bytes and the declaration are unchanged — asking
the same question every run would train people to answer without reading — and drift expires
it, because it was about those bytes.

**Constants and declared-absent columns are in.** `Transform::Constant` adds a column the
file does not have (`""` = nulls); it may only add, never shadow, and it is never inferred.
The split that matters: a target column declared `if_missing = 'null'` (nullable only,
refused otherwise) lets the planner null-fill a file that lacks it with a note and **no
review** — the declaration in the reviewed `.tdy.sql` is the authorisation — while a
hand-written constant *value* ("November is all Ticino") is data the file never contained
and gates behind `--accept` exactly like `decimal_shift`. `if_missing_null` is part of
`target_hash`, so declaring or retracting a fill voids the proofs.

**Declared readings are in (2026-10-02).** Two column options name a reading no value can
establish: `year_pivot = 'N'` (the century of a two-digit year) and `epoch = '<unit>'` (a
count: `seconds`/`milliseconds`/`microseconds` since 1970, or `excel_days`, a spreadsheet
serial — `EpochUnit::ExcelDays`, parsed from the digit string by `engine::excel_serial_micros`,
the fraction rounded to the millisecond since a spreadsheet writes ~15 significant digits,
serials below 61 or past 2958465 refused naming the row before any arithmetic, a time of day
on a DATE refused rather than dropped).
Both are DATE/TIMESTAMP only, refused when set twice, refused together, and part of
`target_hash`. **A declaration authorises a reading**: undeclared, `fit` never tries a `%y`
format or an epoch (a column only `%y` reads is a gap naming the option); declared,
`fit::dated` adds the two-digit formats — every day/month/year order per separator, or a
short list silently chooses the order — with that pivot (`date_order` settles a conflict as
for `%Y`), or binds through the epoch unit as the *only* reading, and the binding carries a
note and **no review** — the reviewed `.tdy.sql` is the authorisation, as for `round`. That
exemption is `fit::review_reasons_for(spec, target)`, used wherever a target is in hand
(`fit`, `fit_pile`'s sidecar reuse, the console's `.accept`): it drops a `%y` reason only when
the target column declares exactly the pivot the spec reads, so a hand-written `%y` under no
or another declared window still waits on a person. Likewise **any `epoch` in a spec is a
review reason** — `format = "%s"` alone included, which is epoch seconds
(`spec::effective_epoch`, the one answer review and conformance both use) ("`datum` reads integers as time (epoch = excel_days), which no value in the
file states"), dropped only when the target column declares that very unit — so a
hand-written epoch sidecar that joined a pile silently before 2026-10-02 now waits for one
`--accept` (or the declaration); a `messy()` query is unaffected, review being a pile
concept. And a declared `epoch` is **enforced**, not advised: `conform::conforms` reports a
`Mismatch::Reading` for a member column read with another unit or none, so a hand-written
sidecar CONTRADICTS and an edited one is refused by every `dataset()` query, naming both
units. `draft` declares neither. The sniffer's
serial-date note now names the declaration instead of SQL.

**The declared wide reading is in (2026-12-05) — step 1 of
`docs/design/2026-12-05-shape-in-the-planner.md`.** Until now `fit` composed a frame and a
binding and never a shape; every `unpivot` was hand-written. A target may now declare
`OPTIONS(from = 'header')` on one column (the key) and `OPTIONS(from = 'cells')` on another (the
value) — exactly one of each, refused with `pointer`/`if_missing`/`epoch`, part of `target_hash`
— and `fit::plan_wide` plans an `unpivot` for a member that has **neither** column by name. It is
a fallback: a long member binds by name as before. The value columns are the header cells no
declared column claims that read as the key's type (`cell_reads_as`, i.e. `type_for` over one
cell), or exactly those `keys = '…'` lists; a TEXT key **must** list its keys, since every header
cell reads as text and an unlisted one would take a `Total` column with nothing checked. Refused:
fewer than two key columns, two header cells that are one key (compared as typed values built by
`engine::build_column_at`, so `1.2.2021` and `01.02.2021` collide), a cell that does not read as
the value type (an `Untypable` whose `source` is the header it sits under). Columns left out are a
note the pile report shows (`fit::NOT_UNPIVOTED`). Three things are load-bearing:

- **Undeclared, `fit` never unpivots.** In a wide file the value column's name appears nowhere, so
  nothing in the file says the cells are revenue; the declaration says it and carries a note and
  no review, as `epoch` does. The gap instead carries a hint (`Gap::NoCandidate.wide`) naming the
  option. Conversely **any `unpivot` in a spec is a review reason** (`fit::review_reasons`) unless
  the target declares the reading for exactly the two columns it makes (`review_reasons_for`) —
  a behaviour change for hand-written unpivot sidecars in a pile, as 2026-10-02 was for `epoch`.
- **`keys` is its own option, not `matches`.** The first cut reused `matches` on the key column as
  the key list, which took aliases away from the key in a long member (`Jahr` for `year`).
- **A header of values is one the sniffer reads as data** (`Kanton;01.02.2021;…` over numbers), so
  under a declared wide reading and a by-name target `fit_framed` retries a headerless frame with
  its first row promoted, and keeps it only if the whole plan passes. `fit_with_frame` is the
  one-frame function everything used to call `fit_framed`.

Four rules came from the review of the first cut, each a silent wrong reading before it
(`tests/wide.rs`, the block under "From the review"): the headed retry stands only if a column
*outside* the wide pair binds by name (`fit::binds_by_name`) — a promoted data row satisfies the
pair by itself; a key cell whose only failure alone is an ambiguity (`01/02/2021`) is a candidate
and the keys typed together settle it (`fit::key_candidate`); a listed key is a value and is
matched **as written**, never through `bind`'s ladder; and the declaration is **enforced** —
`conform` reports `Mismatch::Wide` for an unpivot of a column the declaration does not make a key,
and `fit_pile` re-plans tdy's own unpivot sidecars at every fit, because only a plan sees that
the file has a key an old sidecar lacks. The undeclared hint goes on one column per file. The
corpus's workbooks were counted the same day (design page §9.1): 8 of 221 hold a wide sheet, the
sniffer's note sees none of them, and what they need is a header row of values found under a
title block — neither transposition nor pivot.

**The header search (2026-12-06)** replaced the first-row retry. `fit_framed`, when the sniffer's
frame fails with only `NoCandidate`/`Wide` gaps, asks `header_rows` for the leading rows (64, of
the raw extraction, so indices are `skip_rows`'s) that spell a declared column outside the wide
pair and hold two or more key candidates, and `header_search` tries each as `skip_rows` +
`promote_header`: exactly one passing stands (note naming the row), several are a `Gap::Wide`
naming them, none is the sniffer's own report. Rows above the found header with two or more
fields are not read, so the member carries a review — set on `Fitted.review`, not derivable from
the spec, which is safe only because unpivot sidecars are re-planned every fit. The region split
uses the same search through `Adoption::Fit`'s second function (`searched_frame`): a header run
of years (`STATE | 2008 | …`) cut off by a blank row is one the block sniffer reads as data, so
the adopted window is reframed before `ends_on_run` is asked. That reads the corpus's
`ttb_brewery_state` first sheet as a one-sheet workbook (357 rows, sum equal to a Python pass,
`total` and footnotes dropped runs, five `2015**` headers left out with the note). The
three-sheet original is still refused: `discover_sheets` admits no sheet with a table-shaped
dropped run, and the whole-sheet reading meets the footnotes.

**A sheet that needs a ruling (2026-12-07).** `discover_sheets` still admits a sheet only when
nothing rests on a judgement, but it now also lists `reviewable`: sheets, under a by-name target,
with one passing block beside a table-shaped dropped run, or several passing blocks. In
`expand_units`, no fitting sheet and exactly one reviewable one makes that sheet the plain
member's `region_sheet`; the split then gives it its windows and reviews as for a one-sheet
workbook, plus a shown note (`report::ONLY_SHEET`). Two or more are refused as before, the member
carrying `report::SEVERAL_SHEETS` naming them — a note that belongs to the refusal only, so it is
stripped where a member fits (a hand-written sidecar naming `sheet_name` and `range` settles it).
The fixtures are `regions_review_sheet.xlsx` and `regions_review_two_sheets.xlsx`; a lone `Total`
line would not reproduce it, since the sniffer's whole-sheet frame cuts that as a tail and the
sheet fits outright. The solar workbook's LevelTen sheet fits from the 44-sheet original; ttb does
not, because all three of its sheets hold the layout (three measures). The workbook sweep is
unchanged: 19 plain, 15 expanded, none refused.

**A target can declare the sheet (2026-12-07).** `WITH (sheet = 'NAME')` — `Target::sheet`,
matched as written, refused empty, hashed into `target_hash` only when set. It is what settles
several sheets that each produce the table, and it was chosen over making each such sheet a
member with a review: those reviews ask about dropped lines, and nobody would be asked whether
three measures belong in one column. `fit::declared_sheet` is the one answer: `None` for no
declaration or a file that is not a workbook (the option says nothing about a CSV in the same
pile), `Read(name)`, or `Absent` — a refusal listing the workbook's sheets, also for a one-sheet
workbook under another name. `fit()` reads the declared sheet through `fit_sheet` with no
elimination; `expand_units` asks before `discover_sheets`, so nothing is expanded, and a workbook
lacking the sheet gets `SheetHint::NoSplit` — split, a block of its own sheet could fit and stand
in for the declared one. `conform` enforces it (`Mismatch::Sheet`: an Excel extraction whose
`sheet_name` is not the declared one, unset included), which is also what makes tdy's own
sidecars re-plan when the declaration changes. Tried on ttb: `sheet = 'Taxable Bottles and Cans'`
gives 612 rows, sum equal to a Python pass, one review for the `total` line. `draft` never writes
it.

**Notes directly under the table (2026-12-07)** — the design page's Gap B. Official statistics
end a table with sources and footnotes in the first column and no blank row, so the split has
nothing to split at and each note is a value that does not type. `fit_with_frame` is now a
wrapper over `fit_one_frame` (the one-frame function, so the header search, the region gates and
sheet elimination all get it): when the frame fails with **only** `Untypable` gaps,
`trailing_one_cell_rows` reads the framed table once (`stream::framed_rows`, or the extraction
without the blank-row drop, since `skip_rows` counts a sheet's blank rows and a blank row ends
the run) for the run of rows that ends it, each holding exactly one cell under a table of two
columns or more, at most 256. If the plan passes with the whole run cut, the smallest passing cut
is found by halving — cutting more only removes failures — so the cut begins at a row the plan
could not read and a key-only row above it that does read stays data. The spec gets a `skip_rows`
tail and a note (`fit::NOTES_UNDER`, shown in the pile report) quoting the first line cut; **no
review**, as a one-cell-per-row run dropped by the split asks nothing. It is a fallback, never a
cleaning step: a frame that fits as it stands is not looked at, so notes under a TEXT first
column are still rows with NULLs beside them (the sniffer's `trailing_prose_block` doubt is what
says so for `messy()`; `fit` says nothing). A failure above the notes leaves the uncut frame's
report. Prose holding the file's delimiter is two fields and is not cut. Fixtures:
`regions_notes_under.{csv,xlsx}` (4 rows, 600.00). Corpus: `WealthDistribution` fits (1,188 rows,
sum equal to a Python pass); the infrastructure workbook's `Avg age priv FA` was still refused for
`.....` as a missing value, until `na_values` (next paragraph).

**Rows read that look like notes, and a declared missing-value token (2026-12-07).** Two
follow-ups to the cut. A plan that *passes* and reads a trailing run of one-cell rows as records
now says so: `fit::note_rows_read_as_data` (called by `fit_with_frame` at `Rigour::Full`, one
more read of the framed table) adds a shown note (`fit::ONE_CELL_ROWS_READ`) quoting the first
row and the `skip_rows` tail that would cut the run — a note only, never a cut or a review,
since the rows read and nothing proves they are not data. It is held to a legend's shape: every
cell of the run under a column the plan reads as text or does not read (a cell that reads as a
date or number is a key with its values missing), no one-cell row further up the table
(`TrailingRun.interior`), and no `unpivot` in the plan. Its wording must not contain "notes
under the table", which tests use to mean the cut. And `OPTIONS(na_values = '....., x')` on a
target column (`TargetColumn::na_values`) declares what the source writes for "no value":
`type_for` adds the tokens to the column's `ValueParsing.na_values` (the only ones a TEXT column
gets), on the value column of a wide reading too. Never inferred; refused on NOT NULL and on the
`from = 'header'` column; hashed into `target_hash` only when set; enforced by `conform`
(`Mismatch::NaValues`: a spec column lacking a declared token), which is what re-plans tdy's own
sidecars when a token is added. Retraction is the other direction and conformance cannot see it
(a spec may null more than the target lists, as a person's sidecar does): `fit_pile` re-plans a
tool-written plan that nulls a token neither `sniff::NA_TOKENS` nor the column's declaration
names (`report::undeclared_na`, cached per lock-held plan id) — found when the README example,
with the option removed, still said "fits (existing spec)". `type_for` is now a wrapper over `type_one` that, for a nullable
column that fails, appends a hint naming the option when the column holds cells with no digit
and no letter (at most four distinct, none with a comma) and reading exactly those as NULL makes
it type. `tests/na_values.rs`. Corpus: the infrastructure workbook's `Avg age priv FA` fits
under `sheet`, the wide pair and `na_values = '.....'` — 9,682 rows, 9,588 non-null, sum equal
to a Python pass — so all eight wide workbooks of §9.1 are read.

**The paired-files study and what it fixed (2026-12-10).** `results/paired/` (untracked until
allowlisted) holds the study: for a published cleaned table whose raw files and cleaning script
are in the corpus, write the target(s) and one SQL query that describe the cleaned table, run tdy
on the raw files, compare with the published CSV cell for cell (`PROTOCOL.md`; one folder per
case with `LOG.md` and `RESULT.json`). First wave, 0.5.0, twelve tidytuesday weeks: of 32 tables
in scope, 22 identical and 5 identical but for a published error or a reader difference; 17 of
those 27 by declaration and ordinary SQL, the rest through hand-written sidecars or structural
SQL (section-label rows, multi-row headers over wide layouts, tables side by side). It found one
silent wrong value and the fixes below. A wrong guess of a text encoding: `sniff::settle_encoding`
(called by `sniff_opts` before `verify_types`) decides a text extraction's encoding from the
whole file when verification is on — valid UTF-8 leaves it as it was, anything else is
`sample::detect_encoding` over the bytes an execution would judge, written into the spec with a
note (`sniff::ENCODING_GUESSED`, carried by `fit` and shown in the pile report);
`sniff::is_multibyte_guess` names the encodings under which an ASCII byte can be a trail byte,
and such an encoding in a spec is a review reason (`fit::review_reasons`) and caps the sniffer's
confidence at 0.5. `fit_pile` re-plans a tool-written plan with `encoding` unset whose member is
not valid UTF-8 (one `stream::valid_utf8` pass). A hand-written sidecar with `encoding` unset is
still guessed per query — refusing it would break existing sidecars. And `engine::regions_of_lines`
keeps quote state (`quote_open_after`, under the candidate delimiter most frequent in the
reader's first buffer), so a blank physical line inside a quoted cell is not a boundary.
`sniff::SUMMARY_ROW_DROPPED` is now a shown note. `ValueParsing::keep_whitespace` (utf8
only, not beside `strip`; `build_column_at` skips its trim, so a whitespace-only cell is a value
and an empty one still NULL) is declared by `OPTIONS(whitespace = 'keep')` on a TEXT column
(`TargetColumn::keep_whitespace`): never inferred, hashed only when set, and enforced by
`conform` in **both** directions (`Mismatch::Whitespace`) — unlike `na_values`, the two readings
give different values either way, and the equality is also what re-plans tdy's own sidecars when
the declaration changes. It is a schema change, so `PROMPT_VERSION` became `infer-v7`. The pile
report also shows the frame's leading-skip note (`sniff::is_skipped_leading_note`).
`Regions::header_run` adopts a run whose last row is as wide as the window's first row **or its
widest** (`window_widest`): the study's `PCA_Report_FY18Q1.xls` was refused headerless because
its first record lacks one value (`regions_header_short_first_row.xlsx`; a text file of that
layout is refused before and after, for its band row). The second wave (six cases outside
tidytuesday, on the build with these fixes) found two more: `report::undeclared_na` counted
`sniff::NA_TOKENS` as built-in for a TEXT column, which reads none of them, so a retracted
`na_values = 'NA'` kept nulling under "fits (existing spec)" (`tests/na_values.rs`); and
`Target::timezone` is now stored canonically (`engine::canonical_offset`), since 'UTC' as written
conformed to no spec (`tests/conform.rs`). Known and
not built (each cost a sidecar or structural SQL in the study): a column from the file name in a target (`source_name` is
sidecar-only; five cases used `_member`), a header cell containing a comma in `matches`/`keys`
(four cases; the sanitized spelling works for `matches`), section-label rows as a column,
and a cell range or a multi-row header in a target (`tests/encoding.rs`,
`tests/regions.rs`, `tests/whitespace.rs`).

**A target can declare the text encoding (2026-12-10).** `WITH (encoding = 'windows-1252')` —
`Target::encoding`, stored as encoding_rs's name lowercased (`'latin1'` is `windows-1252`),
UTF-16 and unknown labels refused, hashed into `target_hash` only when set. The stance, chosen
over "every text member is read as declared": **the declaration replaces the guess, not a
fact.** `fit::text_reading` settles it per file from one pass over the bytes
(`stream::byte_census`), before anything is framed: nothing for a workbook or JSON
(`sample::guess_format`, the dispatch the sniffer uses); UTF-16 keeps its detection; valid UTF-8
with non-ASCII bytes is read as UTF-8 with a shown note (`sniff::is_encoding_exception_note`) —
so a pile that moved to UTF-8 one year reads under one declaration, and nothing becomes
mojibake; anything else is read as declared, and **refused** (`FitError::Declared`, which never
reaches the model) when its bytes are not text in that encoding (`stream::first_malformed`), when
`utf-8` is declared over a file that is not, or when a UTF-8 byte order mark opens a file that
is not valid UTF-8 (the executor's decoder obeys the mark over any label). The result travels
as `sniff::FrameOpts { sniff, declared }` — internal, so `SniffOpts` keeps its one public field —
through `sniff_framed`, `sniff_text_block`, `region_frame` and `frame_blocks`; the sample is
decoded with it (`sample::build_as`), since a wrong multi-byte guess can eat a delimiter, and
`sniff::apply_declared` writes it into the spec (a model's frame included) with a note
beginning `sniff::ENCODING_DECLARED` and the declared label. That note is how `fit_pile` sees a
declaration that changed or was retracted in a plan that still conforms: a tool-written text
plan whose note names another declaration than the target's, or none, is planned again. The
multi-byte review reason is dropped only when the spec reads exactly the declared encoding
(`fit::review_reasons_for`). `conform` reports `Mismatch::Encoding` for a text extraction whose
encoding is unset or is neither the declared one nor UTF-8/UTF-16 — which of the latter a member
is, only its bytes say, and conformance reads none; so a sidecar hand-edited to `utf-8` over a
legacy file conforms and reads with U+FFFD and the executor's warning, as it always did. `draft`
never writes it. `tests/encoding.rs`.

**A target can declare `format`, twice over (2026-12-11).** The study's `tweet_json.txt` needed
a sidecar for the format of the file and again for the format of its timestamp. **The file:**
`WITH (format = 'json' | 'delimited')` — `Target::format` (`target::FileFormat`), hashed only
when set, `'ndjson'`/`'csv'` refused (document or lines is read from the file). It replaces
`sample::guess_format`'s reading of the file *name* for every member that is not a workbook;
a workbook is still known by its name. `fit::file_format(path, target)` is the one answer, and
everything on the fit path that asked `guess_format` asks it: `sniff_draft` and
`fit_with_model` (which set `sample.format` after `build_as`), `text_reading` (so `encoding`
says nothing about a declared JSON file) and `region_read_hint` (which takes the target now:
declared JSON is never split at blank lines). `profile` and `draft` do not — neither is handed
a target. `conform` reports `Mismatch::FileFormat` for a non-Excel extraction of the other
kind (Json against everything else), and every plan of a non-workbook member made under a
declaration carries the note `sniff::FORMAT_DECLARED` + label, added in `fit_one_frame`; as
for `encoding`, `fit_pile` re-plans a tool-written plan whose note names another declaration
than the target's, or none. **The column:** `OPTIONS(format = '<strftime>')` on DATE/TIMESTAMP,
repeatable (a list cannot be comma-separated: `'%b %d, %Y'`) — `TargetColumn::formats`. The
stance, chosen over "one more candidate": **declared layouts replace the built-in lists**, so
the declaration is enforceable — `conform` reports `Mismatch::Format` for a column read with a
layout not listed (null-fills exempt), which is also what re-plans tdy's sidecars when the
list changes; retraction is the other direction, and `fit_pile` re-plans a tool-written plan
with a layout neither built in nor declared (`fit::undeclared_format`). `fit::dated` runs
`pick_format` over the declared layouts (ambiguity and `date_order` exactly as for built-in
ones), notes the reading, asks no review, and on failure names a built-in layout that reads
the values. `target::check_strftime` validates at parse by writing one instant with the layout
and building a column from it with `engine::build_column_at`, and refuses `%s` (epoch's), `%Z`
(skipped by chrono: a zone name read in the declared offset), `%z` off a zoned TIMESTAMP (the
executor would store UTC instants in a column that claims wall clock), `%y` without
`year_pivot` and `year_pivot` with no `%y` layout, and `format` beside `epoch`. An undeclared
date gap now ends with `fit::layout_hint`. `tests/format.rs`. `results/paired/rerun.py` re-ran both
waves on this build (SUMMARY's re-run section): every recorded comparison comes out as recorded,
and `loans`, `billboard` and the two tweet tables no longer need their sidecars.

**A target column can be the member's name (2026-12-11).** `OPTIONS(from = 'file_name' |
'file_stem' | 'sheet', pattern = '…')` — `TargetColumn::source` (`target::FromFile`), hashed only
when set. It is its own field, not a third `Wide`: everything that asks `tc.from` asks about the
wide pair. `fit_one_frame` never binds such a column to the file: `fit::named_column` computes
the value with `engine::source_value` (factored out of the `source_name` arm, so planner and
executor cannot differ), refuses a name the pattern does not match or takes nothing from, a file
whose header holds the declared name (`source_name` may only add), and `'sheet'` on a plan that
names no sheet, types the one value with `type_for`, and the plan gets a `Transform::SourceName`
appended after the unpivot and the null fills, a `ColumnSpec` with `source: None` (as a null fill
has — which is what keeps `gate_regions`' "binds a declared column" from counting it), and a note
holding `fit::FROM_NAME`. **No review**: the transform never carried one, the value being derived.
`binds_by_name` and `Target::names_a_column` do not count such a column, and a target of only
such columns is refused at parse. `conform` reports `Mismatch::Source` unless the spec makes the
column with exactly the declared part and pattern, which re-plans tdy's sidecars when it changes;
retraction is `fit::undeclared_source` in `fit_pile` (tdy writes `source_name` only under a
declaration). `report::magnitude_profile` drops such columns from the magnitude check — a branch
number per file is not a unit. The pile report shows `year<-the file name`
(`SourceBinding::from_name`). A plan with `source_name` is not streamed (`stream::can_stream`),
so a large text member under this declaration is materialised; streaming it is the open cost.
`'path'` and `'region'` stay sidecar-only. `tests/source_column.rs`.

**A list item may hold a comma (2026-12-11).** `matches`, `keys`, `na_values`, `files` and
`exclude` go through one splitter, `target::split_list`: an item that begins with `"` is a
quoted item, read as a CSV field (kept as written, outer spaces included, `""` for a quote);
an unclosed quote, text after the closing quote and an empty quoted item are refused at parse,
since a lenient reading would be a different list from the one written. A `"` elsewhere in an
item stays an ordinary character (`Rohr 12"`), so every list written before reads as it did
except an item with a leading `"`. Whoever writes a list uses `target::list_item` /
`list_literal` (which also doubles `'`): `draft` for `matches` and `files` — it split a comma
header into two wrong spellings before, and an apostrophe broke its SQL — `--propose`'s
pasteable line, and the workbench's `add_match`, which still refuses a quote or a newline
because it finds the option's string by its quotes. `target_hash` hashes items one by one, so
nothing there changed. `tests/list_options.rs`. Next from the study's list: a cell range in a target (in, below, with the multi-row header).

**A target column can be the file's section labels (2026-12-14).** `OPTIONS(from =
'section_labels'[, pattern = '…'])` — `TargetColumn::sections` (`target::FromLabels`), one column
per target (`Target::sections()`), refused with `pointer` or a second `from`, hashed only when
set. The executor half is a new transform, `Transform::SectionLabels { column, into, pattern }`
(`engine::section_label` is the one test of a label: `column` filled, every other cell empty,
and the pattern matching, whose capture group is the value): label rows are removed and `into`
is appended, empty above the first label and in an all-blank row. It refuses `into` shadowing a
column, a one-column table, two labels with no record between them (nested sections — taking
the inner one would lose the outer in silence), and, unless the table is truncated, a label
with nothing under it at the end and a table with no label. `validate()`: once per spec, after
the last framing transform, before `unpivot`/`source_name`/a valued `constant`. Not streamed.
It is a schema change, so `PROMPT_VERSION` became `infer-v8`. The planner half is in
`fit_one_frame`, before anything is bound: when the target declares such a column, the file's
header does not bind it and the draft has no step, `fit::sectioned` reads the framed table once,
whole, and returns the draft with the step inserted **directly after the framing** (the column
then binds by name, `source = into`, and is typed by the ordinary `type_for`), or a
`Gap::Sections`, or nothing (a JSON member, a transposed frame). Directly after the framing,
not at the end: a row step the frame carries (a model's `fill_down` on a value column) would
fill the cells beside a label and make it a record of the section above; placed first, the
executor's step sees exactly the table `sectioned` read (unit test in `fit.rs`). The label column is the first column, always; a sidecar can name
another. Rules that are load-bearing:

- **Only a pattern says which rows are labels.** Nothing in a file marks a one-cell row as a
  label rather than a record whose values are missing. `review_reasons` makes any
  `section_labels` step a review reason; `review_reasons_for` drops it only when the target
  declares that column **with a pattern** and the spec reads the same one. Declared without a
  pattern the step is planned and the member waits, the note listing the labels it took. (The
  first cut dropped the review on the declaration alone, as `epoch` does; but `epoch` names a
  unit, and a bare `from = 'section_labels'` names nothing about which rows.)
- **Under the declaration a file is one table.** Blank rows part the sections, so
  `region_read_hint` answers `None`, `discover_sheets` takes no block route and `expand_units`
  maps `SheetHint::Read` to none — split, only the first section would have a header. The header
  search (`header_searchable`) runs for such a target too: `header_rows`, with no wide pair, takes
  a row that spells every column the file must hold (all but the label column, a column from the
  member's name and a declared null fill) — which is how a sheet under a title block is framed
  when the sniffer reads its header as data.
- **One-cell rows after the last record are no labels**: `sectioned` cuts them with a `skip_rows`
  tail and a `NOTES_UNDER` note. A one-cell row a pattern does not match is a record; at the end
  of the table the existing notes-under cut takes it, anywhere else a NOT NULL column refuses it
  (`refused-misspelt.csv`: `Mne` for `Men`).
- Where `sectioned` refuses, the label rows are still in the table, so `Untypable` gaps of the
  other columns are dropped from the report — consequences, not second problems. Rows above the
  first label under NOT NULL and a member with no label are `Gap::Sections` too (the second
  falls through to the null fill when `if_missing = 'null'` is declared).
- `conform` reports `Mismatch::Sections` for a step with another pattern or feeding another
  column, which re-plans tdy's sidecars; `fit::sections_replan` covers what conformance cannot
  see: a step the target no longer declares, and a declared column the plan null-fills (made
  before the declaration). A plan that binds the column to one the file holds stands — the first
  cut re-planned every such member at every fit.

The pile is `testdata/section_labels/` (`22_section_labels.py`): four members fit (one already
long, one a sheet), three are refused, and `tests/section_labels.rs` asserts 25 rows and 435 —
a reader that kept the label rows would count 34. Checked on the study's `bls-2020.xlsx` with
the step added to its hand-written sidecar (three-row header, six sections): 209 rows and the
same sum per section as a Python pass. Not built: nested sections (census `h03a`). The
multi-row header that case needed its sidecar for is the next paragraph.

**A target can declare a header in several rows, and a key per row (2026-12-15).**
`WITH (header_rows = 'N')` (2 to 8) — `Target::header_rows`, hashed only when set — says the
header of every delimited or workbook member spans `N` rows, read as `promote_header` reads
them (upper rows filled rightward, each column named by its filled cells joined with a space;
that joined name is what `matches` spells). Under it `OPTIONS(from = 'header', row = 'k')` —
`TargetColumn::header_row` — may be declared on several columns, one per header row, so
`Target::wide()` now returns a `WideDecl { keys, value }` and not a pair. The executor half is
one field: `Transform::Unpivot.levels: Vec<HeaderLevel { row, name }>`, one more output column
per entry holding that header row's cell over each value column. The cells come from
`RawTable::header_levels`, which `promote_header` records (`engine::promote_header_levels`,
looked up by column name, so no other transform has to maintain it) — **never by splitting the
joined name**: skipping empties is what `promote_header` does, so an empty cell leaves no trace
and a level would shift up in silence. `validate()`: a level's row within the spec's
`promote_header` rows, each row and name once, no name the output has. Not streamed
(`stream::can_stream`). A schema change, so `PROMPT_VERSION` is `infer-v9`. Rules that are
load-bearing:

- **The height is a statement about every member, not a fallback** — unlike the wide reading
  and the section labels. A fallback was weighed and rejected: a one-row frame that happens to
  pass under a target that declares two rows reads the second header row as a record (`CHF`
  under `Amount`, a TEXT column) with nothing said. So `fit_framed` does not try a frame that
  promotes another number of rows at all (`frame_is_declared`; the sniffer promotes one, a
  model may promote more) and goes to the header search, whose candidates are now windows of
  `N` rows (`header_windows`: no blank row in the window, the joined names spell every column
  the file must hold, and under a wide reading two or more key columns). Exactly one passing
  stands; none is `FitError::Declared` naming the nearest rows and what they do not spell, or
  that one row alone spells the columns (`no_declared_header`); a candidate that failed keeps
  its own gaps. `conform` reports `Mismatch::HeaderRows` for a delimited or Excel spec that
  promotes another number of rows or none — which also re-plans tdy's sidecars when the height
  changes; retraction is `fit_pile` re-planning a tool-written plan that promotes more than one
  row under a target that declares none (the sniffer never does). A pile mixing heights needs a
  target per height; a list (`'1, 2'`) would be the compatible extension and is not built.
- **Which columns are keys is said by a row that can say it**: a typed key (its cell reads as
  the type) or one that lists `keys` (`fit::key_decides`, `row_keys_accept`). A TEXT key with
  no list takes what its row holds over those columns — an empty cell NULL where nullable, a
  `Gap::Wide` naming the column where NOT NULL — and a target whose keys are all such is
  refused at parse. Two columns alike in every declared row are refused, as two header cells
  that are one key are, compared as typed values per row.
- **A hand-written by-row unpivot keeps its review** (`fit::review_reasons_of(spec, target,
  manual)`; `review_reasons_for` is the `false` case). Under the one-key reading conformance
  checks which header cells a sidecar unpivots (`wide_contradiction`), because the column's
  name is the cell; under `row` the name is a join, so only a plan — which reads the file —
  checks them. tdy's own unpivot plans are made again at every fit, so the exemption holds for
  those; the reuse path and the console's `.accept` pass the plan's method.
- **A block is a candidate table when the declared header is found in it** (`gate_regions`
  reframes each block through `searched_frame` under a declared height): the block sniffer
  promotes one row at most, and without this two stacked tables were read as the lower one plus
  a review about the rows above.

`fit::note_rows_read_as_data` changed with it: it now looks at plans that unpivot (a cell under
an unpivoted header is read as the value column reads it) and does not count the rows a
`section_labels` step takes as one-cell rows of the table. Found on the BLS pile, where the
`NOTE:` line under the last section was twelve records with NULL counts and nothing said; with
`employ_n BIGINT NOT NULL` it is cut as notes under the table. Level columns are left out of the
magnitude check (`report::magnitude_profile`).

The pile is `testdata/header_rows/` (`23_header_rows.py`): three members fit (one a sheet with
merged cells and two years side by side), two are refused, and `tests/header_rows.rs` asserts
32 rows and 528 — a planner that also unpivoted `Total` would report 1056. Checked on the
study's six BLS workbooks with **no sidecar**: `header_rows = '3'`, `year`/`major`/`minor` by
row, `from = 'section_labels'` with a pattern — every year-by-section count and sum equal to an
openpyxl pass (36 groups; 228 rows each). Not built: a pile mixing header heights, and a
header repeated above each stacked table with no blank row (census `h03a`, `h08`).

**A target can declare where the tables are on a sheet (2026-12-16).**
`WITH (ranges = 'C46:R61, C80:R95')` — `Target::ranges`, stored in one spelling
(`spec::a1_text`), hashed only when set, refused at parse when two share a cell, one is a single
row, or `header_rows` makes all of one header. It speaks about workbooks only, as `sheet` does.
`fit::declared_ranges` is the one answer for a file: `None`, `Read(Vec<DeclaredRange>)`, or
`Refused` (the declared sheet is absent, or there are several sheets and no `sheet`).
`report::expand_units` asks it **first** and makes each range a `Unit` with `declared` set and
`window` unset — so no discovery, no split, no dropped-run reviews — named by the existing region
ordinal, its place in the list (`book.xlsx#3`); one range leaves a plain member. `fit_range`
frames the cells as a sheet of their own (`OpenSheet::frame_block`); under `header_rows` the
header is the range's first rows, always, never searched for. `fit()` on one file refuses several
ranges, naming the pile. A model is never asked for a frame. No schema change. Load-bearing:

- **A range does not grow with its table.** `fit::range_surroundings` looks at the row directly
  above and below and the column on either side, over the range's own span, not counting cells of
  another declared range: two filled cells or more are a review (the `table_shaped` rule), one is
  a note. It runs in `expand_units`, not in the plan, so a reused plan is asked the same and the
  acceptance carries. The sheet's first member notes every other row holding two cells or more
  (`RANGE_OUTSIDE`) — a fourteenth table under thirteen ranges is otherwise read by nobody.
- **The spec always carries the ordinal** (`region_ordinal`, 1 for a lone range), so blank rows
  are treated alike, and `conform` (`Mismatch::Range`) holds range *and* ordinal to the list: a
  spec with another member's range is one table counted twice. A hand-written sidecar for a lone
  range may leave the ordinal out. Conformance is also what re-plans tdy's sidecars on a change;
  retraction is `fit_pile` re-planning a tool-written plan whose note begins `fit::RANGE_READ`.
- `MemberReport.range` is what the workbench titles the member with and what `p` dispatches
  (`.profile … --range F3:H5`): a range need not span the sheet, and `--rows` does.

Found on the way, and older than this slice: `header_search` took a candidate with **no record
under it** as passing, since every check on a value passes where there is none. Such a candidate
is now set aside and stands only when no other exists and nothing above it looks like data (a
file that is only a header).

The pile is `testdata/ranges/` (`24_ranges.py`): five members, 20 rows, 282 (a reader that took
the percentages too would report 482), one that has outgrown its range, two refused;
`tests/ranges.rs`. Checked on the study's energy workbook with no sidecar: thirteen ranges,
`header_rows = '2'`, `country`/`year` by row — 1,554 cells equal to an openpyxl pass, and both
published tables equal through the study's own SQL and compare scripts. Not built: ranges that
differ between workbooks of one pile, an open-ended range, and locating a table by its title.

`Gap` is at clippy's `result_large_err` limit (128 bytes): the hint is a `Box`, and `long_form`
became `Box<str>` to pay for it. A new field there needs the same treatment. `tdy draft` notes a
wide file (`sniff::WIDE_LAYOUT`) and the declaration that reads it long, and never writes it. The
pile is `testdata/wide_exports/` (`21_wide_exports.py`): four members fit (one already long), four
are refused, and `tests/wide.rs` asserts 835.75 over 19 rows — a planner that also unpivoted
`Total` would report 865.75. Not built: transposed frames and pivot (the page's steps 2 and 3),
and a workbench remedy that writes the declaration.

**`tdy draft` scaffolds a target from a pile** (`src/draft.rs`): sniffs every file, groups
columns by sanitized name, carries verbatim spellings as `matches`, merges types by widening
(Int+Decimal → DECIMAL, anything+Utf8 → TEXT with the conflict named), counts per-file
presence, and hints `date_order`. It deliberately does NOT merge synonyms (`datum`/`date`
stay two visible columns) — the declaration is where a human states intent, so the draft
makes each remaining judgement a one-line edit instead of making it. The emitted SQL always
parses (`Target::parse`), and `tests/draft.rs` pins the round trip: over a pile with one
vocabulary, the *unedited* draft fits every file it was drawn from. A drafted DECIMAL whose
scale is above 6 (the sniffer's cap for money it knows by shape, so the scale came from a
currency-formatted cell holding a float) also declares `round = 'half_away'`, with a comment
calling the scale float noise and naming DOUBLE as the other edit — a later row one place
longer would otherwise refuse the unedited draft (`draft_float_money.xlsx`, generator 18).

Swept against the real corpus (draft → fit, scratch copies, 170 CSV piles + 31 multi-sheet
workbooks): every identical-header pile fit unedited (6/6); every overlapping-header pile
needed exactly the declared-absent/exclude edits the comments point at (12/12); and the
152 heterogeneous piles (unrelated files sharing a directory) now get a **grouping note** —
draft clusters files by column-name overlap (Jaccard ≥ 0.5, greedy) and says "these look
like N datasets, draft each group separately" (fires on 147/170 piles, silent on the 23
plausible datasets). Real multi-sheet workbooks: 15/31 fit unedited, 16/31 refused as
ambiguous frames — correctly, they are one-sheet-per-year/state books where many sheets
produce the drafted table. No crashes, no wrong answers, in either sweep.

**Slice 5 is in — frames, in two tiers.** The corpus's biggest gap was JSON documents with
several record arrays ("N candidate record arrays", thousands of files). Tier one is
deterministic elimination over **enumerable frames**, in two domains: JSON record arrays
(`sniff::json_record_pointers`) and workbook sheets (`sniff::frame_excel_sheet` — each sheet
framed independently, because a title row is a fact about a sheet, and the cover page in
`sheet_frames_one_fits.xlsx` is deliberately the *biggest* sheet so ranking alone cannot
settle it). `fit` tries the declared table against every candidate — exactly one fits =
**proved by elimination** (note, no review); several fit = `FitError::AmbiguousFrame` naming
them and the sidecar field that settles it (two well-typed different answers; the `two_fit`
fixtures differ only in their sums, which is the point); none = the ordinary gap report for
the ranked candidate. The elimination pass runs cheap gates only (`Rigour::Gates`); the sole
survivor pays the whole-file verification once.

Tier two is `fit::plan` (async, what the CLI now calls): when deterministic planning fails
with something a frame could cure — `Unreadable`, or gaps that are all
`NoCandidate`/`Untypable` — and a backend is configured, the model is asked for the *frame
only* (`infer_spec` reused whole; its columns are discarded exactly as the sniffer's are).
Everything downstream is proved, but nothing proves the model's frame is the only reading,
so the plan carries a review reason naming the model and the frame, and `dataset()` refuses
it until `--accept`. A proven ambiguity (`AmbiguousFrame`, ambiguous separator/date) never
reaches the model: declarations settle those. Provenance records `method = "llm"` and the
model. `tests/frame_proposer.rs` covers both properties offline against a hand-rolled
loopback mock; `tests/live_backend.rs` has the paid version.

**The pile as data: `src/report.rs` + `--json` + `tdy mcp`.** The fit-the-pile orchestration
(sidecar reuse, acceptance carryover, all-or-nothing lock) lives in `report::fit_pile`,
returning a serializable `PileReport`; the CLI's text is `render_pile_text` over it —
line-compatible with the old output because tests read it — and `--json` (global flag; also
on sniff/check) prints it raw. Each refused member carries `Problem`s with machine-usable
fields (kind, column, want, tried, the file's header, the remedy in `message`).
`src/mcp.rs` serves the same surface over MCP stdio (`tdy mcp --root DIR`): hand-rolled
newline-delimited JSON-RPC (a page of protocol; an SDK would cost a dependency tree and an
MSRV negotiation), handlers call only the non-printing lib functions (stdout is protocol),
every path is confined to `--root` via canonicalisation (`fileio::confine`) — tool args,
refs inside SQL, the members a target's globs resolve to, and lock member paths, enforced
where each file is *opened* (`MessyFunc`, `dataset::resolve`, `fit_pile`), not only in the
pre-parse, because the pre-pass and DataFusion tokenize the SQL independently —
and **acceptance is refused unless the server was started with `--allow-accept`**: the
review gate's whole meaning is that a human judges, so delegation to an agent is the
operator's explicit act, never a default. `tests/mcp.rs` drives it as a subprocess.

**The terminal UI is `tdy-tui`, a workspace member** (`tdy` stays the root package so the
published crate keeps its small tree; **CI must say `--workspace`** or cargo builds and lints the
root package alone). The workbench is now its *only* mode — the classic target-only review
screens (`app.rs`, `ui.rs`, and their `tests/render.rs`) were deleted in slice 3 once
Pile/Member/Evidence moved behind the workbench's own `Context`; nothing in the crate reaches
them any more. `remedy.rs` survived that deletion unchanged: it edits the target **textually**
and re-parses to prove the edit took effect (never re-serialises the AST, which would delete
the human's comments), and the workbench's confirm overlay calls it exactly as the classic
accept screen did. The parity tests that used to pin the classic screens' behaviour live on
under the same names inside `tdy-tui/tests/workbench.rs` and `tdy-tui/tests/wb_render.rs`, now
asserting on the workbench's `Context::Member`/`Context::Evidence` instead.
Three rules are load-bearing: acceptance is reachable *only* from the evidence screen and only
one member at a time (`a` elsewhere does nothing, and the gate is the console's own two-step
`.accept` grammar, not a UI-only shortcut); every target write is preceded by a shown diff; and
the remedy menu is ranked by `--propose` (which of the file's columns can actually produce the
declared type) rather than listed in file order — which is why every `.fit` the workbench
dispatches carries `--propose`: the launch line (`.fit T --dry-run --propose`, in
`main::dry_run_target_mode`), `f`'s refit, and `f` on a browser target. Without it
`MemberReport.proposals` is empty and the menu falls back to the file's header in file order.
The "what tdy sees" panel is the **raw head**, read as bytes and shown as text
(`console::raw_head`) — the file's own header spelling and unparsed values, which is what a
`matches` clause needs — and it needs no sidecar, so a refused member (the one whose screen
most needs it) gets it too. For a **workbook** member, `raw_head` also carries `grid`, a
bounded 20x12 read of one sheet (xlguard-bounded, extraction's own `render_cell`), so that
panel shows the spreadsheet's own header spellings and raw values, not just its shape — the
first sheet by default, `[`/`]` in the workbench (File and Member views alike, clamped not
wrapping) or `--sheet NAME` on `.show` stepping to another; "a tab per sheet" is done in this
keyboard form, not as rendered tabs, since two keys already page the one grid the panel has
room for. The remedy menu still falls back to `Problem.header`, which it is built from
regardless of which sheet the panel shows. That read is
**bounded, and says so**: `sheet_grid` is the only place that knows both the cap and the
sheet's true extent, so it appends a `…` cell per row when it clips columns and a final `…`
row when it clips rows — a window shown as if it were the whole sheet is how someone writes a
`matches` clause for a column they never saw. Both renderers also name the sheet the grid came
from (`grid of sheet "N":`), since the panel lists every sheet directly above it. **The workbench draws real widgets, from a palette by meaning** (2026-09-06):
the pile is a ratatui `Table` whose columns are the target's declared columns, each
member's binding under the column it supplies, and `PileReport` now carries what
that needs — `columns` (name, SQL type, nullability, `matches`) and `drift` (the
lock's disagreement with the directory *before* the fit, cleared when a fresh lock is
written), both skipped in JSON when empty. Green fits, red GAP, yellow REVIEW and
"no lock"/"dry run", in the pile, the member view and the browser alike; the selected
row is reversed everywhere, as the browser's `List` already was. The member view's
raw head is sized to its content, its header line colours `--propose` candidates green
and problem-implicated cells (the two `Betrag`s, a long-form holder) yellow, and a
problem renders from `Problem`'s *structure* (tried names and header one per line),
not its CLI prose. Preview, query results (types under the names), the workbook grid
and evidence rows are `Table`s with numerics right-aligned. Two couplings to respect:
`wb_ui::pile_header_rows` is the arithmetic `Workbench::follow_pile_selection` uses,
so the pile's head lines and the table's header row are counted in one place; and
`main_scroll` stays the single scroll offset (the table is fed pre-sliced rows rather
than a `TableState`, which would keep its own). Slice 2a (2026-09-07) added the frame's
chrome: help and confirm are floating popups (`popup_rect` + `Clear`, one cell inside the
pane), help leading with the keys of the *current scope* (`HELP_KEYS` carries a `Scope`;
`current_scope` reads focus and context); the header names root (`~`-shortened, elided
from the left so the target, its lock state and the backend stay whole — `Workbench::backend`
is set by the runtime), plus a DRY RUN badge; the status line spins on `Workbench::tick`
(advanced by the runtime once per loop, zero in tests) and `Workbench::note` strips the
root from paths; the console wraps lines by character (`wrap_line`) and marks a scrolled
transcript; borders are rounded and the browser draws no right border, so the right
column's blocks draw the seam's junctions (`Seams`, `seam_set`) — the main block has no
bottom border because the console's top border is that line, which is why
`main_inner_rows` subtracts one border row for it, not two. Slice 2b: `g`/`G` jump between
members that `needs_attention` (anything not `fits`), `/` toggles `Workbench::pile_filter`
(`PileFilter::Problems` hides the rest; arrows move among `visible_pile_rows`, and the
filter is a workbench preference, not part of the context); a multi-sheet workbook's pane
title names the sheet on show (`sheet 2/3 "Umsatz"`); and a column note in the spec
summary (`column \`name\`: …`) shows the first three raw values of that column under it,
read from the raw head beside it (`decision_examples`: the grid by header cell, a text
file by the extraction's delimiter) — never a guess at which column was meant, so a
column it cannot find shows nothing. **The edit loop** (2026-09-07): `Workbench::after_edit(path, ok)` turns a successful `$EDITOR`
round-trip on the pile's target or a member's sidecar (`watched_files`, sheet sidecars included)
into a dispatched `.fit <target> --dry-run --propose`, through the console like any shortcut;
the runtime stats `watched_files` once a second (`changed_since`, re-baselined after every
command so a fit's own writes are not news) and a change made elsewhere lands in the status
line via `notice_change` as "… changed on disk — f refits", never as a refit nobody asked for.
The draft-merge view was decided against (design page §5). `tdy::progress`
(owned `Sink`, so a fit can run on a spawned task) is what lets the status line narrate; a
transient remark must use `Msg::Note`, never `Msg::Progress`, or the UI stays busy forever and
takes no keys but `q`. The same discipline now reaches query results too:
`progress::Event::Note` carries a low-confidence spec warning from the query pre-pass through
the sink instead of being printed by its caller directly, so the workbench's status line
narrates it and the CLI's `stderr_sink` prints the same text it always did — one event type,
one place either frontend has to handle it.

**The workbench is `tdy-tui` — `browser.rs`, `workbench.rs`, `wb_ui.rs`.**
`browser.rs` is a tree over `console::list_dir` (dirs first, companions folded, confined at the
root); `workbench.rs` is the frame's pure state machine — `Key` in, `WbAction` out, no I/O —
and owns focus (`Tab` cycles console → browser → main), the main pane's `Context`
(`Empty`, `File` with or without a sidecar, `Query`, `Pile`, `Member`, `Evidence`), and every
keyboard shortcut; `wb_ui.rs` reads that state and changes nothing, so `tests/wb_render.rs`
asserts on real drawn text via `TestBackend`. `main_scroll` is **one** offset shared by every
context that scrolls (all of them now), so it resets on every context *change* — Pile↔Member,
into Evidence, into a fresh Query — while a same-path `show_file` update keeps the scroll the
user set. Carrying an offset across is not cosmetic: a paged-down pile then opens a short raw
head past its end, and a blank pane reads as an empty file. **One code path**: a browser or main-pane
shortcut (`s` → `.sniff <selected>`, `f` on a target → `.fit <it>`, `t` → `.edit` the target,
`d`/`D` → mark/`.draft` the marked files, Enter on a directory → `.cd`, Backspace → `.cd ..`)
never acts directly — it produces the identical `WbAction::Dispatch(line)` a typed line would,
so the two cannot drift and the console scrollback is a complete, literal audit trail of the
session. `tests/workbench.rs` pins this as an equality, not a description
(`shortcut_and_typed_line_produce_identical_dispatches_after_cd` and its sibling). The
browser's status column is its own compact glyph vocabulary (`✓ 0.95`, `✗ stale`, `no lock` /
`locked` / `drift (N)`) — deliberately not `render_listing`'s long form (`sniffed 0.95
(heuristic)`, `stale`, …), which stays what `.ls` prints; a 26-column pane has no room for the
long form, and the ruling this slice made is that the browser and `.ls` are allowed to say the
same fact two different ways. **A single background task owns the `Session`**
(`spawn_console_worker` in `tdy-tui/src/main.rs`): the UI sends lines over an unbounded channel
and the worker runs them one at a time, in arrival order — a plain queue standing in for the
console's own one-statement-at-a-time serialization, so two shortcuts fired before the first
finishes cannot run out of order or against two different `SessionContext`s. A `.tdy.sql`
target — named, or the one discoverable file when none is named — opens the workbench rooted
at the target's directory with an initial `.fit <name> --dry-run`: a review tool must not write
on open, so the launch fit never touches the lock or carries over an acceptance, and `f`
refits for real. Anything else (no target and none or several discoverable, a directory, or a
data file) opens the plain workbench, rooted at the directory or, for a data file, its
directory, showing it. `.abort` — Ctrl-C on an empty console prompt dispatches it — discards a
buffered SQL statement, in the workbench exactly as in the plain console; a staged remedy diff
is cancelled separately and locally, with Esc or `n` on the confirm overlay.

**The console is `src/console/`** (`parse` — pure grammar; `Session::run` — one line in, an
`Outcome { echo, text, payload, ok }` out; `line` — the prompt's editor as a state machine;
`repl` — the TTY loop and the piped batch runner). `tdy` with no subcommand and both stdio ends
a TTY now opens the workbench when `tdy-tui` is on `PATH` — the design's §5 end state, landed
with slice 3 (2026-09-02): tdy-tui without a named target IS the workbench, so there is no
longer a wrong place to land someone. Without `tdy-tui` installed it falls back to the console
with a one-line stderr note; piped stdin always batches; `tdy console` still forces the plain
console explicitly, and `tdy ui`/`tdy-tui` remain its other doors. Its `text` is the CLI's text
because `src/commands.rs` produces both — the CLI arms print what `commands::*_text` return,
and `tests/console.rs` asserts the console's `.fit`/`.sniff`/`.draft`/query text equals the
binary's. A completed `CREATE TABLE` statement never reaches DataFusion (which cannot execute DDL):
`Session::create_target` parses it with `Target::parse` and writes it verbatim as
`<table>.tdy.sql` in the session's cwd — refusing to overwrite an existing target unless
the exact statement is repeated (`pending_ddl`, `.accept`'s two-step rule; any other
dot-command or blank line resets it). The query context is deliberately **not** kept across statements (a re-sniff between
two queries would serve a stale `MemTable`). `.accept` is two steps in the session itself
(`pending_accept`), and any other command in between resets it — `.abort` included, since it is
a command like any other, not a special case carved out for the review gate. `evidence` lives in the library
(`src/evidence.rs`); `tdy-tui` no longer re-exports it — every caller inside `tdy-tui` reaches
it as `tdy::evidence` directly.

The console's raw-mode line editor (`src/console/line.rs`, `src/console/repl.rs`) recalls
history by prefix when something is typed (fish's Up: `.sn` then Up skips every `.fit`;
a prefix nothing starts with leaves the draft alone) and plainly when nothing is. It needs
`crossterm` for key events, so `crossterm` is a **direct** dependency of `tdy` itself — root
`Cargo.toml`, not only `tdy-tui/Cargo.toml`. `ratatui` alone stays `tdy-tui`-only, and that
is what the root `Cargo.toml`'s workspace comment now says.

A relative path inside console SQL — `messy('x.csv')`, `dataset('t.tdy.sql')` — joins onto
the **session's** cwd, the one `.cd` moves, not onto the root. That is
`provider::Confinement { root, base }`: `base` is where a relative reference is joined,
`root` is the whole of what is allowed, and `Confinement::at_root` (the MCP server, every
older caller) makes them the same directory. Splitting them is not a convenience — with
`base` fixed at the root, a `.cd sub` followed by `SELECT ... FROM messy('x.csv')` read a
same-named file at the root instead of the one `.ls` had just listed, and exited 0. The
confinement is enforced in `MessyFunc`/`DatasetFunc`, where the file is opened;
`run_sql`'s `RestoreCwd` exists because `prepare_specs` reaches the same file by ordinary
relative I/O against the *process's* directory, and the two routes have to agree.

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

`docs/design/2026-09-05-munging-taxonomy.md` is the survey those gaps came from:
110 operators, one canonical name each with every other system's synonyms, and a
verdict per operator. Read it before concluding tdy is missing something — and
before concluding it is not.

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

**Workbook members are in (2026-09-07).** `docs/design/2026-09-07-workbook-members.md`.
A member is `(path, sheet: Option<String>)` — `src/member.rs`'s `MemberRef`, two fields in
the lock and the sidecar fingerprint, textual `book.xlsx#Q1` only where a person reads or
types it (report, `_member`, `--accept`, `.accept`, `exclude`), and a typed reference is
**resolved against the members that exist** (`MemberRef::resolve`), never split by rule.
A sheet member's sidecar is `<file>#<sheet>.tdy.toml` (`sidecar::load_member`/`save_member`;
the old forms are the `None` case). `fit_pile` asks `fit::discover_sheets` which sheets pass
the gates: none or one keeps a plain member (the `one_fits` fixture and every existing lock
are unchanged); several become one member per sheet, each fully fitted by `fit::fit_sheet`
and carrying a note naming the sheets that did not fit. The single-file `fit()` still refuses
several fitting sheets with `AmbiguousFrame` — "the spec for this file" has no single answer;
the pile is where "which members?" is asked. **Drift is per file**: the file's hash covers
every sheet, so a changed workbook is one `Changed` and the refit rediscovers the sheet set;
`Duplicated` is per (path, sheet). `dataset()` never lists a workbook's sheets itself.
Regions (several tables stacked in one text file or sheet) landed 2026-09-08 — see
**Regions are in** below.
Follow-ups from its review, landed the same day: `MemberRef::resolve` returns `Err(candidates)`
when a reference could mean two members (a `#` in both a file name and a sheet name), and every
caller names both rather than picking one; `EntryStatus::Sheets(n)` is what `.ls` (`sheet specs
(n)`) and the browser (`✓ n sheets`) say about a workbook expanded into sheet members, `Stale` if
any sheet sidecar is; the workbench's fallback remedy excludes the sheet member by name, not the
whole workbook; and a pile with sheet **or region** members says "member(s)" where a plain
pile says "file(s)".
`tests/dataset.rs::acceptance_is_per_sheet_member` is the end-to-end proof that `--accept` takes
one sheet's judgement and leaves its sibling alone. **The magnitude check** (`src/magnitude.rs`,
2026-09-07): with three members or more, each member's median absolute value per numeric column
(a bounded typed head, `engine::preview`) against the median of those medians — a member counts for a column only with at least `MIN_ROWS` (5) non-null values in it, because a one-row file's "median" is that row and a pile of small files would be flagged on ordinary variation (0.3.1) — 10× above or
below is a review reason recorded in the **lock, not the spec** — a fact about the pile — and the
console's `.accept` reads both places. Medians, not totals, so a partial month is a non-event. A
member it cannot judge (under `MIN_ROWS` values, or fewer than `MIN_MEMBERS` members with a typical
value) gets a `unit not checked:` note under it instead of silence, in piles of two or more. **Swept against the corpus**
(`scripts/sweep_workbooks.py`, 2026-09-07): of 34 multi-sheet xlsx/xlsm workbooks, 18 stay a
plain member and 16 expand into sheet members — the sixteen the draft slice had refused as
`AmbiguousFrame` — with no refusal, error or timeout. Re-run it after touching discovery.
Re-swept 2026-10-01: 19 plain, 15 expanded, none refused. The solar workbook the
declared-rounding merge (0f81fd3) had refused — a drafted `DECIMAL(38,15)` the fit then refused
for a value's sixteenth place — fits, since the draft now declares that rounding. The
expansion that merge lost stays lost, and rightly: `AssetSubsidies`' second sheet holds 16-place
floats under a `DECIMAL(38,1)` drafted from the first, which the 2026-09-07 sweep expanded by
rounding them to one place in silence (and by unioning a percentages sheet with a dollars
one); declaring the rounding by hand expands it again.

**Regions are in (2026-09-08).** `docs/design/2026-09-08-regions.md`. A member
is now `(path, sheet, region)` — `MemberRef` in `src/member.rs` gains a third
field, `region: Option<u32>`, the 1-based ordinal of a table stacked in a file
or sheet, counted in file order. Textual form is `report.csv#2` (a text file's
second block) or `book.xlsx#Q1#2` (sheet `Q1`'s second block); `MemberRef::resolve`
tries every right-to-left split, including a region candidate whenever the
rightmost segment parses as a positive integer, and keeps only members that
exist — `Q2` is a sheet, `2` is a region, and a sheet literally called `2`
alongside two regions is the ambiguity the resolver names, exactly as a sheet
name already is. The sidecar is `report.csv#2.tdy.toml` /
`book.xlsx#Q1#2.tdy.toml` (`sidecar::sidecar_path_for(file, sheet, region)`,
`load_member`/`save_member`); `EntryStatus::Regions(n)` is what `.ls` and the
browser say about a file split into region members; the lock's `Member.region`
and `Drift::MixedGranularity` extend to the triple, since a file listed whole
and by region is the same mistake as whole and by sheet.

Mechanically a region is a **row window**, not a name that carries its own
rows: `Extraction::Delimited` gains `region: Option<RowWindow>`
(`{ start, end, ordinal }`, 0-based half-open raw physical line numbers of the
file — physical, so a record carrying a quoted newline occupies as many
indices as it spans lines, which is what `regions_of` counted; both
`extract_delimited` and `stream.rs`'s `advance_raw_index` advance by
`1 + embedded`, and subtracting the embedded newlines instead (the first cut)
shifted every later block's window up by one and ate its header — applied
before anything else — `skip_rows`, `promote_header` and every transform act
inside the block, exactly as they act on a whole file). A sheet has no
row-window field at all — `range` already says which rows — so a sheet region
carries only `region_ordinal: Option<u32>` beside the `range` `fit::fit_region`
writes. Detection is `engine::regions_of(path, sheet, limits) -> Result<Regions>`:
it splits at runs of blank lines or rows, keeps blocks of at least three rows,
and returns nothing when the file has exactly one run at all — a table with
blank padding above or below it is not split. It returns what it *dropped*
alongside what it kept (`Regions { windows, dropped, block_width, window_widths, window_widest }`): with a
window applied nothing reads a run below the minimum, so every member of the
file names those lines in a note the CLI prints, and a dropped run is a review
reason (`Regions::table_shaped`) by either of two rules — any of its rows holds
two or more non-empty fields, or its first row is as wide as the first kept
block's; the `>= 3` rule says a `Total;;1500` line is not a table, and a person
rules on whether it was data, while one cell per row over a wider table (a
banner, footnotes) asks nothing. Each rule alone was tried and missed data:
same width alone missed a recap block and a 72-cell "US population" row under
a block that opens with a one-cell title; two-fields alone missed a one-column
table's own continuation. Text fields are counted by `nonempty_fields`, which
opens a quote only at a field's first byte — `Rohr 12";5;60.00` is three
fields, not one. Those blocks are *candidates*: `fit::gate_regions`
tries each against the target with the cheap gates, in the frame `fit_region` will fit, and
only the blocks that pass are members — got wrong first, when every run of three rows became
one, so a title banner was a member that fit nothing and the workbook sweep refused 15 of 16
workbooks; a failing block now joins the dropped runs (survivors renumbered), and none passing is the file read whole with no
region notes. A block whose own frame promoted no header is not a candidate
either (`fit::promotes_header`): a blank row proves a boundary, a header is what
tells one block from the next, and a headerless banner or two-cell footnote block
passed a positional `col_N` target's gates by position alone and stood in for the
sheet — the corpus's ttb workbook, which is now read whole as before regions. Nor is
a block that binds none of the declared columns, which under an all-`if_missing`
target "fit" as rows of NULLs. When no block passes, the file is read whole — and
if the split saw a block with its own header there and the target binds by name
(`Target::names_a_column`: a column not named `col_N`, or one with `matches`), that
member carries a review (`the split found a table with its own header at lines a–b
that does not fit …`), since a by-name target missing a headed table is evidence
the whole-file reading is wrong. A purely positional target binds by position by
construction, so the same failure is no such evidence — and asking on every such
sheet (15→33 reviews in the corpus sweep, first cut) is a question always answered
yes, which trains people to answer without reading. And only when the missed
block's promoted header is plausible (`fit::header_is_plausible`: no cell parses as a
number over a numeric column) — the block sniffer promoted `Alabama | 88165 | 0 | n/a`
in the corpus's ADP-31 state tables, a data row, and asked a false question on 13
sheets; such a block gets a note (`the split found a block at lines … whose header
reads like data`) instead. The test decides only whether to ask, never which blocks
are candidates. Its cost: a by-name target that misses a year-headed block
(`STATE;2008;…` over numbers) gets the note, not a review. All-headerless or
all-banner files stay unreviewed. A one-row run as wide as the block directly below
it, blank lines between, is that block's header cut off by a blank row — but only
for a block whose own frame promoted no header (`Regions::header_run`,
adopted by `fit::frame_blocks`, which `draft` shares; both executors skip the
blank row inside the window). Adopting on width alone made `Meier;Bern` the
header of a headed `Name;City` table and `Name|City` a data row, silently;
not adopting at all left a headerless block bound as `col_N`. Since 2026-10-01 the
adopted run may be title lines and the header in one run, as official statistics lay
them out (`Regions::header_run`: the run's *last* row as wide as the block, a window
above or a dropped run) — but only when the adopted frame's header ends on the run's
last row and passes the gates; otherwise the block is framed as before. `fit` adopts it
also over a promoted header that reads like data, and then the member waits on a person
(`row a (…) is read as data under the header adopted from lines x–y — accept only if
that row is data, not this table's header`), never a note alone: `Sales report;Q1 2025`
over `State;2024` is that shape, and a note let its unedited draft serve `State | 2024`
as a row (2624, not 600). `draft` never adopts over a promoted header
(`fit::Adoption::Draft`). The text sniffer skips a leading run of lines whose only filled field is
the first (`Table 1. …;;`, a title padded to the table's width as Excel writes CSV) as it
skips one-field ones — but only when the row after the run is then promoted as the header
with two or more filled fields, and never when the run reaches the end of the probe; a
single column with a trailing `;`, a headerless file whose first record has empty fields
and an `id;;;` first row are "first cell only" too, and the first cut cut their rows. So
`regions_padded_titles.csv` gives the three members its sheet layout does. ADP-31's run above the states ends in the "United States" total, so it is
not adopted and that sheet is still read whole. It streams the text
(`regions_of_lines`) rather than materialising it, so memory is O(runs), not
O(file): measured 3.9 MB peak RSS on a 50 MB fixture
(`tests/regions.rs::regions_of_streams_a_large_file`, `#[ignore]`, run by hand
under `/usr/bin/time`, since a peak-RSS claim is not a `cargo test` assertion).
`draft_target` pays this same streamed pass once per text file, on top of the
sniff's own whole-file type verification: measured on a debug build over a
50 MB single-block CSV, `tdy draft` wall time moved from ~37.6 s with the
regions pass skipped to ~39.2 s with it in, a ~4% cost. Counting every line's
non-empty fields for `table_shaped` (2026-10-01) took it to ~49.0 s against
~37.3 s (+31%, three runs each); one `match` per byte in `nonempty_fields`
brought it to ~44.1 s against ~37.7 s, ~17% — under the ~25% that would call
for more, so it is left there.

The review line: several blocks means `report::expand_units` gives each its
own member, each carrying `report::region_review_reason`'s text — "table `i`
of `n` in this file, split at blank rows — accept only if it is the same kind
of table as the others" — and `dataset()` refuses it until
`--accept report.csv#2` (or `.accept` in the console); exactly one proper
block means one plain member with the window and a note, **no review** —
but only when nothing table-shaped was discarded, because the elimination
proves the block is the only *reading*, never that the lines outside it were
not data. A region sidecar is trusted for exactly one block and both places
that say which are hand-editable, so `load_member` requires `source.region`
and the ordinal the spec's own window carries to agree, and `fit_pile`
refuses to reuse a spec whose window is not the block the split found — a
text window by its lines, a sheet block by the A1 `range` and ordinal that
`fit::block_a1` computes for the frame too; without those two, an edited window
made two members total one block twice, and a sheet block renumbered when one
more block passed the gates was read twice (3300.00 where the file held
2406.00). tdy's own sidecar that disagrees is re-planned with a note naming
both windows (`sidecar window was …; re-planned`), acceptance not carried; a
`manual` one is `CONTRADICTS`, a person's to settle. A sidecar the
loader *refuses* is still re-planned, never a hard failure, but the refusal is
now a note on the member (`sidecar refused: …; re-planned`) — discarding a
person's edit in silence left the member reading exactly as before with
nothing to say why. Two members with one name (a file literally called
`report.csv#2` beside a split `report.csv`) share one sidecar path and cannot
be two specs, so `expand_units` refuses the whole pile before anything is
fitted rather than letting the collision surface at `--accept`. The same
collision reaches `exclude`, which is applied twice — as a glob over files in
`lockfile::resolve_excluded`, then as an exact member reference in
`expand_units` — so one entry matching in both passes dropped a file *and* a
block and still exited 0; an entry that matches both is now refused as
ambiguous, which is why the glob pass reports what it removed instead of the
member pass walking the directory again. And when a
plain member reuses a hand-written *whole-file* spec, the split's dropped-run
note and review reason are reworded rather than attached — that spec reads
those lines, so the question becomes whether reading the whole file is
intended, and the gate stays. `fit::region_frame`
frames a block from the block's own rows — a text block sniffed as its own file
(`sniff::sniff_text_block`), a sheet block as a sheet of its own
(`sniff::frame_excel_block`) — because the whole file's frame let a banner
choose the separator and count itself into a `skip_rows` that, inside the
block, deleted rows the block does have; a sheet block's A1 `range` has to be
offset by the used range's own start (`col_letter`), since `regions_of` counts
rows of the used range, not of the sheet, and the naive address read a sheet
whose data starts at C5 against blank margin instead. A sheet passes
`discover_sheets` through its blocks too, but only when exactly one passes and
nothing table-shaped was discarded: sheet expansion asks nobody. `tdy draft` gains the
same split (`sniff::sniff_text_block`, via a scratch file), skipping a block with one
field per line (named in a `NOTE`, so the unedited draft of a banner-topped export fits),
drafting from the block whenever the split separated anything (one block with a dropped
line above it used to fall through to a whole-file draft that declared the title line's
values as columns, and the fit then read the real header as a data row, silently). A
workbook is split the same way since 2026-10-01, on the sheet the whole-file sniff reads
(`sniff::pick_sheet`, `fit::frame_blocks` over an `OpenSheet`), its blocks labelled as
`fit` names the members (`book.xlsx#i` — a one-sheet workbook's member stays plain); a
sheet under a banner used to draft positionally (`col_N`) from the whole-sheet sniff.
Draft skips, besides one-field banners, a block that is no `fit` candidate
(`FramedBlocks::draft_kind`: no promoted header, or on a sheet one that reads like data —
`regions_footnoted.xlsx`'s two-cell footnotes, ADP-31's states) and, when no block is
left, drafts the file whole, as `fit` reads it. A text block whose promoted header reads
like data is drafted from its own frame, as before (`State;2024` under a title line); one
under a run of title lines and a header makes the file drafted whole, with a NOTE. A sheet of a workbook
with several is drafted from its blocks only when one table is left and nothing
table-shaped (the condition on which `discover_sheets` admits it): split otherwise, the
draft fit no sheet, and the corpus sweep's ttb, ADP-31 national and occupational-health
workbooks were refused (`regions_{footnoted,three}_sheets.xlsx`). Every other block's
columns are drafted separately, naming which block each came from; presence and
heterogeneity notes count physical files, not blocks — got wrong first, when
the grouping note fired across one file's own blocks as though they were
unrelated files. `source_name` gains `from = "region"` (`SourcePart::Region`),
the block's ordinal as a column. The workbench carries `MemberReport.window`;
a region member's title reads `report.csv#2 · rows 6–9` (1-based, inclusive);
the raw head bolds the rows inside the window, dims the rows outside it, and
puts the `--propose`/problem marks on the *block's* own header line
(`window.start`, not line 0), which keeps them since that line is inside the
window. `watched_files` watches `report.csv#2.tdy.toml`, the sidecar a region
member actually has.

Follow-ups from its own review (2026-09-08): the two filesystem fallbacks
that resolve a typed member reference — `sidecar::resolve_ref` and the
console's `.accept` — asked only whether a sidecar path *existed*, and
`report.csv#2.tdy.toml` is the path of sheet `"2"` and of region 2 alike, so
`MemberRef::resolve` saw two candidates and `tdy validate`, `tdy check
--against` and `.accept` could not name a single region member.
`sidecar::declares_member` reads the sidecar's own `source` block instead;
one file, one declaration, at most one true candidate. `sheet_sidecars`'s
numeric-tail exclusion has a floor of 1 (`is_ordinal`), so a sheet literally
named `0` is listed again. `stream`'s past-the-end refusal mirrors
`engine`'s `raw_index <= start` rather than "no rows", so a window on blank
lines inside a file is empty on both executors instead of missing on one.
`tdy fit TARGET FILE` on a stacked file names the split it did not do
(`fit::stacked_note`). `tempfile` is a dev-dependency again: `draft`'s block
sniff takes its scratch file from `fileio::scratch_file`, inside the
process-lifetime cache `clear_cache()` already removes.

Out of scope, named on the design page: tables sitting **beside** each other
in a sheet (a two-dimensional segmentation problem a declared `range` already
answers by hand), splitting on anything other than blank rows, and a region
inside a JSON document — a JSON array's frame question belongs to the pointer,
not to this.

**Profiling is in (2026-10-01).** `docs/design/2026-10-01-profiling.md`; taxonomy K5.
`src/profile.rs` says, per column of the **framed raw table** — the strings `fit` binds
against, after the frame's `transpose`/`skip_rows`/`promote_header` (the same split
`engine::apply_spec_transforms` makes), a region window or a sheet `range`, before any body
transform or cast — non-empty/empty (trimmed; a column's `na_values` count as empty), distinct,
min/max of the raw strings by byte order, the top five, and every **shape** (`profile::shape`:
a digit is `9`, a digit run keeps its length up to 8 and is `9+` past it; a letter is `A`/`a`,
a same-case run `A+`/`a+`; whitespace one space; anything else itself), under the file's own
spelling (`header_origin` — two `Betrag`s stay two `Betrag`s). Three rules hold it to the
design: **it infers nothing and writes nothing** — the frame is a fresh sidecar's
(`sidecar::load_member`), else the sniffer's with `verify: false` and no backend, never saved
(a refused member is the one that most needs it); **the bounds are stated, not hidden** — past
10,000 distinct values a column says `AtLeast(10000)` and gives no top five, past 64 shapes the
rest are one `(other)` row, a shape first seen past the 10,000th tracked is counted only in
`(other)` and sets `shapes_complete: false` (then no renderer names a "most frequent shape" —
it could be the one nobody tracked), and `--head N` sets `complete: false`, which every renderer says on
its *first* line (`commands::profile_heading`, shared by the CLI text and the workbench); and
**it reads what a query reads** — text goes through `stream::framed_rows`, which is
`execute_with`'s own reading half (`drive`: measure, frame the header, hand rows over) without
`Plan::push` or the casts, so memory is O(columns × caps). Measured: a 50 MB CSV with a unique id
column profiles at **12 MB peak RSS, 2.6 s wall** including writing the file
(`tests/profile.rs::profile_streams_a_large_file`, `#[ignore]`, run by hand under
`/usr/bin/time` on the release test binary). Excel, JSON documents and a `transpose` take
`engine::extract` and materialise within `[limits]`. Four doors, one function
(`profile::profile_member`): `tdy profile FILE [--sheet] [--rows A-B] [--column NAME|#N]
[--head N]` (`--json` prints the profile), `.profile` with identical text
(`tests/console.rs` holds them equal), `p` in the workbench's File and Member contexts and on a
browser file (`Context::Profile { profile, selected, detail }`; Enter for a column's detail,
which is `profile_text`'s `--column` output verbatim; Esc back, then closed), and a read-only
`profile` MCP tool confined like the rest. A member's profile is of that member: `--rows` is the
block as its title counts it (1-based, inclusive) — physical lines of a text file, the **sheet's
own A1 rows** with `--sheet` (refused outside the used range, which is named; the heading names
the A1 `range` read) — framed by `fit::region_frame` unless a fresh sidecar reads exactly that
block. `MemberReport.rows` (and `rows_sheet`, when the member's name does not carry the sheet)
is set from the split for every block member, fitted or refused, in a dry run too, so `p`
dispatches `--rows` for every block; `window` keeps meaning the executed spec's own. A member
reference (`report.csv#2`) reads the block its fresh sidecar names and without one is refused as
"no fresh sidecar for report.csv#2 — name the block with --rows A-B …", never as a missing file;
`profile::resolve` splits references and, given a root (console, MCP), confines every candidate
data file before reading a sidecar beside it. A JSON document with several record arrays names
the one read and the candidates in the heading, and `--pointer /q2` picks another. Two columns with one name make `--column NAME` an error offering
`'#3'`/`'#4'`; picking one would be a guess (`\#3` names a column literally called `#3`).
The streamed width is measured only over the rows `skip_rows` keeps (`stream::measure`, at most
`tail` pending widths), as the engine rectangularises after the skip; measuring a skipped title
wider than the table had given the streamed table phantom `col_N` columns. A 103 MB / 3M-row
CSV profiles at 19 MB peak RSS, 4.9 s; its `count(*)` stayed at 76 MB peak across that change.

**A document is a record (2026-10-02).** `docs/design/2026-10-02-json-records.md`. About
7,900 of the corpus's 8,136 JSON files hold one object each, and tdy declined them or read a
one-element array inside them as the table. `Extraction::Json` gains `record` (serialised only
when true, so no existing sidecar changes): the object at `pointer` (the root when absent) is
ONE row, its keys in the document's own order — `src/jsondoc.rs` is a small ordered parse,
because serde_json is built without `preserve_order` and turning it on would reorder every map
in the tree. Anything but an object there is named and refused; it is never implied. The
sniffer writes it only for a root object with no array in it; one with arrays keeps its array
reading (`messy()` on a document whose point is its `rows` must not start returning one row)
and its note names the record reading. In `fit` the record is one more **frame**: for a root
object the candidates are the record first, then `json_record_pointers`' arrays, through the
same `fit_by_elimination` — so villagerdb's `1-up-cap.json` is the item, by elimination of its
three arrays, not a one-row table of buy prices; two fitting are `AmbiguousFrame` naming
`record = true` and `pointer = "…"`; a root object with no array is fitted directly with no
elimination note. A target column reaches a nested field with `OPTIONS(pointer = '/nh/x')`
(`TargetColumn::pointer`): `matches` binds the top-level key, `fit::pointed_values` reads each
candidate through `engine::json_pointer_value` — the executor's own function — and the
pointed-at values are what is type-checked; the plan carries it as `ColumnSpec.pointer`, so no
executor code is new. One key opened at two pointers is two columns (the collision check keys on
`(position, pointer)`); a NOT NULL column whose pointer finds nothing is refused naming the row;
`conform` enforces a declared pointer as it enforces `epoch`; `target_hash` hashes it only when
declared. `region_read_hint` answers `None` for JSON — a blank line in pretty-printed JSON is
not a table boundary. `tdy draft` reads a pile's root-object documents as records unless every
one is sniffed onto an array at the same pointer: top-level scalars, and every scalar leaf down
to depth 4 named from its path (`games_nh_sellprice_value`) with `matches` and `pointer`
written; a top-level array is one TEXT column of JSON; an array further down cannot be a column
(a pointer onto one is an error) and is named in a NOTE; types are the sniffer's guess over
every value in the pile, in sample-sized chunks widened together; the grouping note compares
top-level keys, since which games a villager appears in is one key's contents. The pile is
`testdata/json_records/` (`20_json_records.py`), and `tests/records.rs` asserts its sums.
Review fixes (same day) that a change here must not undo: "no array anywhere" counts EMPTY
arrays — `{"status":"ok","count":0,"rows":[]}` is zero records, so the sniffer declines it
naming the array, and `fit` falls back to the record frame only when the target binds the
envelope's keys (`sniff::empty_array_record_frame`) — and any member read as one record that
holds an empty array **waits on a person** (`fit::empty_array_reason`, from a plan and a reused
non-manual sidecar alike), because the elimination never saw that array's zero-row reading: a
"no results" month beside siblings settled on `pointer = "/rows"` was served as one row of
envelope data; a root object whose every value is an
object is read with a 0.25 doubt, since it may be a map of records; when no frame of a root
object fits, the gap report is the frame that bound the most declared columns, ties to the
sniffer's own (`FrameCandidates::ranked`), so neither an API dump's real gap nor a record's is
buried under another frame's "no column binds"; `jsondoc`'s duplicate
check is a key-to-slot map (a scan made a 200,000-key object take 342 s; 3.9 s to sniff now);
a NOT NULL column whose pointer finds nothing is its own gap (`Gap::NothingAtPointer`). In the
draft, `tdy draft --records` forces the record reading where every document is read through
the same array (which otherwise keeps the array draft, with a NOTE); a top-level key merges
into the same-named column a root array or NDJSON file gave; and a leaf under a key every file
has is "null where absent", not an invitation to `if_missing`. Swept against villagerdb
(release build, symlinked scratch copies): draft → `if_missing = 'null'` only where the draft's
plain "in N of M" asks for it (2 for villagers — `birthday`, `collab`; **none** for items) →
fit → `count(*)` equal to the file count, values pinned against the sources and, for items,
three sums equal to a Python pass over the files. **483 villagers**: draft 1.0 s, fit 2.9 s,
refit 0.9 s, count 0.6 s, under 60 MB. **7,443 items**: draft 1.4 s / 43 MB, first fit 92 s /
1.4 GB, refit 32 s, `count(*)` 24 s / 1.1 GB, `--json fit --dry-run` 31 s, console `.ls` 17 s.
None of that is quadratic: it is one 47 KB sidecar per member (121 columns, each typed one
spelling out its whole NA vocabulary) — 335 MB of TOML parsed and fingerprints checked on
every refit, query and listing (`.ls` takes as long with the target moved away). Those are
the numbers with `plans = 'sidecars'`; **Plans in the lock** below is the slice that took
them to 5 s, 6 s and 0.6 s.

**JSON data is read by `src/jsondoc.rs`, not serde_json** (2026-10-02). serde_json holds a
number as u64/i64/f64, so `12345678901234567890123` read as `1.2345678901234568e+22` and a
thirty-digit amount lost its tail, silently, on every JSON path; its `arbitrary_precision`
feature keeps the text but changes how every `serde_json::Value` number serialises through
anything else (a `Value` written as TOML became a table), so it was tried and reverted. The
reader is a strict RFC 8259 recursive descent over a `&str` with serde_json's nesting limit
(128), its refusal text, line and column, and its `is_eof` classification — the NDJSON
truncated-last-line diagnosis rests on that — so every message reads as it did. Its `Node`
keeps keys in document order and each number as its source text, rendered into a cell only
when one is asked for (header discovery and the sniffer's walks never render), by
**`jsondoc::render`'s rule**: if serde_json held the number exactly (u64/i64, or an f64 whose shortest rendering
denotes the same real number — compared as normalised decimal digits, never as floats), the
cell is serde_json's rendering (`1e3` → `1000.0`, `-0` → `-0.0`); otherwise it is the source
text verbatim. That is not "nothing moves": a float64 column moves where serde_json was wrong.
Built without `float_roundtrip`, serde_json reads a 17-digit literal as `significand as f64`
then one multiply or divide by a power of ten — two roundings — and lands one ULP off for about
one value in ten (10.6% of a random float column of 595k rows; `0.09743057599473337` read as
`…336`). Such a literal is not exact by the rule, reaches the Float64 cast as written and is
parsed correctly rounded: a correction, pinned by
`json_numbers::a_seventeen_digit_double_is_correctly_rounded`. An integer written without
fraction or exponent past u64/i64 is never exact, even when a double equals it
(`100000000000000000000`, not `1e+20`). Every data path goes through it — the record and
array extractions, NDJSON in `engine` and `stream`, `json_pointer_value`'s re-read of a nested
cell (whose JSON text `Node::to_json` writes from the reader's tree, numbers verbatim, keys
sorted and escapes as serde_json wrote them), the sniffer's walks and the draft's leaves. Two
orders are kept on purpose: a record array's header and the sniffer's walks follow the
**sorted** key order `serde_json::Value` gave them (`engine::JsonHeader`,
`Node::sorted_entries`), because a header must not reorder because the reader changed; only a
record's own header is in document order, as before. serde_json stays for tdy's own JSON
(`--json`, MCP, the JSON Schema). `jsondoc`'s differential test reads every JSON fixture both
ways and requires agreement but for inexact numbers. Typing did not change: an integer past
i64 stays text or fits a declared `DECIMAL(38,0)`; a long decimal parses exactly into
`DECIMAL(p,s)`, or is refused under the rounding rule. A plain literal (no `e`/`E`) that
serde_json would print in exponent form keeps its written text too (`0.00000123`, not
`1.23e-6`; `0.000000000000000001`, not `1e-18`), because a `DECIMAL` column refuses exponent
form and main refused those values for that reason; a literal written with an exponent keeps
serde_json's rendering as before. And **typing never chooses float64 for a literal no double
is** — one predicate, `numfmt::shape(..).float_unsafe()`, a byte scan with no allocation and no
float arithmetic, asked by the sniffer's sample (`sniff::guess_type`), the draft (which runs
`guess_type` over every value) and the whole-file verification (`stream::verify`, which reads
each float64 column a second time as raw text in the same pass). A literal is unsafe when (a) it
carries more than 17 significant digits, counted on the mantissa's digits with leading and
trailing zeros (fractional or an integer's) not counted, or (b) it is written as an integer that
is not exactly a double (its odd part `d >> t * 5^z` reaches 2^53 — integer arithmetic:
`9007199254740993` is unsafe, `9007199254740992` and `18014398509481984` are not). Within 17
digits a double reads the nearest value, which is float64's nature, so `0.12345678901234567` and
`%.17g` output (`43.789593000000004`) stay float64 — a round-trip test was tried first and moved
127 real files for exactly such literals. A column holding an unsafe literal is `DECIMAL(38, s)`
when every value fits (no exponent, no integer past i64, integer digits plus scale at most 38),
TEXT otherwise, each with a note naming the value and what a float64 would read it as; an
integer past i64 beside fractions is TEXT, as a column of such integers already was. The scale
of a DECIMAL chosen from the sample is the sample's, and a later longer value is rounded
half-away with its note, as for every sniffed decimal; one chosen by the whole-file pass is the
widest scale any value in the file has. In a draft, a column some file typed away from float64
for such a value is never widened back to DOUBLE by another file's floats (`merge` would):
`draft::settle_no_double` measures every value of every file holding it as float or decimal —
DECIMAL(38, widest scale) when all fit, with a comment naming the value and no rounding,
TEXT with the "settle it" comment otherwise; rounding is declared only when a sighting could not
be measured (a block framed from a scratch copy). It finds such a column by the sniff note's
words (`sniff::NO_DOUBLE`, `no_double_value`). Float+decimal with no such value still widens to
DOUBLE. `--quick` skips the whole-file pass and says so — including that such a literal past the
sample is then read rounded without a word; a target
that declares DOUBLE is the person's choice and `fit` does not audit it. Swept against main over
9,678 files (every corpus csv/tsv/json/ndjson/jsonl and every fixture): one real file moved
(`emissions.csv`, two columns written with 18 significant digits, `25.62775822916507630000` →
`DECIMAL(38,20)`) and one fixture (`json_shapes_precision.ndjson`, three columns → DECIMAL).
The whole-file pass costs 1.24× on a 114 MB CSV of four float columns (2.57 s → 3.18 s, best of
three: a raw twin of each float column plus the scan) and nothing measurable on mixed files. Cost: the common
decimal (≤15 significant digits written, a power of ten within ±22) is laid out directly,
pinned against serde_json over random decimals, since there serde_json's parse is one exactly
rounded operation; anything else asks serde_json. A 100 MB NDJSON `count(*)` went 4.5 s →
5.0 s streaming (best of three, a loaded machine), the 7,443-item pile's 24 s did not move,
and every corpus JSON file sniffs byte-identically — of 8,136, one file's values changed
(`majorIncidents-2020-01-06.json`: 2,828 coordinates written with 17 significant digits,
which a double's shortest rendering cut to 16 — and 320 of which serde_json's non-roundtrip
parse also put one ULP off — now as written).

**Plans in the lock (2026-10-02).** `docs/design/2026-10-02-plans-in-the-lock.md`. A target
may declare `plans = 'lock'` (`'sidecars'` is the default and everything before it; any other
value is refused). It is a fact about storage, not meaning, so it is **not** part of
`target_hash`: switching voids no proof. `tdy fit` plans every member exactly as before — no
"try the pile's plan first" shortcut, which would skip the elimination that refuses an
ambiguous frame — and only where the result goes changes: a member with no sidecar file gets
none; its `ParseSpec` is recorded once in the lock's `[[spec]]` table (`lockfile::LockedSpec`:
`id`, method, model, tool and prompt version — no `created_at`, which is the lock's own, nor
`sampled_bytes`, a fact about one file — and the spec flattened beside them, laid out as a
sidecar's `[spec]`), and the member names it (`Member.spec`). `plans::spec_id` is blake3 over
the sidecar serialiser's output with `notes` cleared, then the method and the model, written
`b3:<hex>`; notes are per fit of one file and the only thing that differed across villagerdb's
7,443 plans. The provenance is in the id because the review a model's frame needs is rebuilt
from it: the same spec from the sniffer and from a model are two entries, and a provenance
edited in the lock no longer hashes to the id (`a_known_plan_has_a_known_id` pins the toml
printer; a mismatch in a lock another tdy wrote says so, `plans::written_by_note`). An entry carries
the notes every one of its members begins with and each member keeps only the tail
(`Member.notes`), so the whole list is lossless and in order — storing each member's 122
notes would have been a 43 MB lock. `LockedSpec` deserialises **by hand**: `#[serde(flatten)]`
swallows unknown keys, and an unknown key in an entry must be refused exactly as in a sidecar.
`lock_version = 2` exactly when there is a spec table (`Lock::version_for`), so a lock without
one is version 1 byte for byte; `Lock::load` reads the version alone first and refuses any
other by number, refuses a version-1 lock carrying plans and a member naming a plan the lock
does not hold. (0.3.1 does not get as far as the number: it fails on the unknown `spec`
field, and on `plans` in the target before that.)

The rule every caller asks — "what is this member's spec?" — is written once,
`plans::Plans::plan_for`: **the member's sidecar file wins when it exists** (through
`sidecar::load_member`, every old check intact; a refused one is an error, never a fall-back
to the lock), else the plan its lock entry names — **and only if that plan reads the member's own sheet and
block** (`reads_its_own_member`, the checks `load_member` makes of a sheet or region sidecar):
a `spec =` line is text, and two swapped lines made one block read twice with exit 0 — and
only if the member's `plan_check` (blake3 of the id, path, sheet, region and file blake3,
`plans::plan_check`, written by `hold_plans`) matches: the sheet/block check alone left a plain
member pointable at a sibling's conforming plan, read with the sibling's frame.
`Plans::new` validates and identifies each
distinct entry once and indexes the members; `report::fit_pile` (reuse), `lockfile::drift`
(`SpecEdited`, via `Plans::current_digest`), `dataset::resolve`, `commands::check_text` and
`main::check_json` (`commands::lock_held`), `provider::validate_quiet`, `profile`
(`lock_frame`; `plans::find_holding_lock` and `resolve_held` for a caller handed a file and
no target — locks beside the file and up to three directories above), the console's
`.accept` and `.ls`, and the workbench go through it. `messy('file')` does not: it is a
question about a file, not a member.

Load-bearing details. A lock-held plan's freshness is `plans::State::AsLocked` — the bytes
the lock recorded — so `dataset()`, which has just run `drift`, pays no second hash. An
acceptance of a lock-held plan is tied to its **id** (`Member::recorded_digest`; its
`spec_digest` stays empty), and `report::carry` carries it only while the identity of the plan
the member has now (`identity_for`, computed only in that case) is that id — the same plan
written out as a sidecar by a switch to `'sidecars'` carries, a different one asks again; a
sidecar-held member carries exactly as before. A sidecar that appears beside a lock-held
member after the fit is `Drift::SidecarOverrides` (one `exists()` per such member) until a
pile fit records the member as sidecar-held; `tdy fit T FILE` says so when it writes one. `Plan::edited`: an entry whose content no
longer hashes to its id was changed in the lock, which is derived state — `dataset()` refuses
it (after conformance, so a non-conforming edit says "no longer produces"), and `fit`
re-plans it with a note. Under `plans = 'lock'` a member that *has* a sidecar keeps it (a
stale or refused tool-written one is rewritten in place, as ever): nothing is deleted except
by `--prune-sidecars`, which plans the member afresh, moves it only when `spec_id` matches,
counts moved / kept (manual) / kept (differs), deletes **after** `Lock::save`, and is refused
on a sidecars target. Under `plans = 'sidecars'` a plan read from an old lock is written back
out as a sidecar.
`fit_pile` identifies a fresh plan through `Interner`: a JSON serialisation recognises a plan
already seen (equal JSON, equal value, equal identity) so the TOML identity is computed and
the spec held once per distinct plan — per member it cost what serialising a sidecar costs,
30 s and 1 GB on the first fit. `.ls` reads the directory once (`Companions`); a file with no
sidecar used to cost two directory scans, quadratic over a lock-held pile. The workbench
watches the lock instead of sidecars that do not exist (`MemberReport.in_lock`), and the
member view says the plan is in the lock and a sidecar overrides it. `tdy draft` writes
`plans = 'lock'` at `report::PLANS_HINT_AT` (200) files, before `date_order` (whose own
comment would swallow a comma); `fit` on a sidecars target that just wrote 200 sidecars of one
plan says so once through `progress::Event::Note` — never into the pile text.

Measured on villagerdb items (7,443 one-record documents, 121 columns), release build, the
same build and machine, two runs each, `plans = 'sidecars'` → `plans = 'lock'`: `count(*)`
over `dataset()` 23.7–24.0 s / 1.15 GB → **5.2–5.4 s / 78 MB** (what is left is building 121
typed columns for one row 7,443 times — §6's next thing); refit 25.7–25.8 s / 1.44 GB →
**6.0–6.1 s / 421 MB**; console `.ls` 16.8–17.4 s → **0.56 s**; first fit 95–114 s / 1.30 GB →
**58.8–59.1 s / 407 MB**; draft 1.6–1.8 s either way. 348 MB of sidecars become a **2.8 MB
lock** (one `[[spec]]`). The pre-slice binary (c17f6ec) on the same machine: first fit
97–101 s, refit 31.4 s, `count(*)` 23.5–23.7 s, `.ls` 16.2 s — the sidecar path is no slower,
and its refit is faster (conformance once per member, not twice; `engine::preview_whole`
lets the magnitude pass reuse a dry run that read the whole member). Count 7,443, nh sell
8,218,228 over 4,167, nl sell 6,193,900, softwood 154 under both storages, equal to a Python
pass over the files. `tests/plans.rs` is the slice's suite.

**tdy is scored on an external benchmark.** `scripts/download_pollock.sh` and
`scripts/run_pollock.py` run the Pollock data-loading benchmark (VLDB 2023,
2,290 files each with one isolated deviation from RFC 4180) through Pollock's
own metrics, so the numbers compare with the paper; it writes `results/pollock/`
(its summary and per-file rows are tracked, see `results/README.md`). Last run (2026-09-07, after the
compression guard and the long-form change; identical to the run before them):
2,287 of 2,290 load, record F1 0.991 (tying duckdbparse), cell precision 0.996
against recall 0.942 — tdy emits more cells than the source and almost never a
wrong one, which is `PadNulls` widening rather than dropping. Re-run 2026-09-30 after
regions, on the rebuilt binary: the summary is byte-identical to the 2026-09-07 run. It found two defects nothing else
had, so re-run it after touching extraction or framing.

## Real data

`scripts/download_corpus.sh` clones twenty-six public data-wrangling exercise repositories
into `corpus/` (gitignored, ~7 GB, 9,881 files). `TDY_CORPUS=corpus cargo test --release --test
corpus -- --nocapture` sweeps them: never panic, never hang, anything read confidently is
reproducible, plus a survey. `--release` is not optional: the per-file time assertion is
calibrated on an optimised build, and unoptimised calamine takes ~95 s over a 10 MB workbook
the release build reads in ~6 s. Nothing in CI sees it, so anything it *finds* has to become a
fixture in `testdata/` — that is what `12_late_surprises.py` is. The 2026-09-03 sweep's own
findings live in `gap_reports/AUDIT_FINDINGS.md` (gitignored, like every `gap_reports/`
report); its fixtures are `15_audit_defects.py` (below).

`.gitignore` carries two rules worth knowing before writing a file. The manuscript lives in
a repository of its own, and `paper/`, `literature/`, `gap_reports/`, `review_reports/`,
`skeleton_reports/` and `.paperblueprint/` are ignored here as a guard — a review command's
report written in this repo is never versioned. And `results/` is an **allowlist**: a new
run output is untracked until its path is named there (and in `results/README.md`); the
Prolific records in `results/labeling/` carry participant ids and stay out.

Current state (re-swept 2026-10-02 in release, with a document read as a record: 3 tests
passed in 750 s, no panic or hang): of 9,881 files, 5,009 are read confidently (51%), 4,868
read unsure (49%) and 4 declined; those four are xlsx, still Office `~$` owner-lock stubs,
which is correct. **0 of 1,374 real CSVs declined** (15 before the type-verification work).
The 990 JSON documents the 2026-10-01 sweep declined ("no array of records") are one
object each and are now read as one record; the 4,443 unsure JSON files are unchanged by
design — a lone document that also holds an array keeps its array reading and its doubt,
and it is a pile's target that chooses the record (json: 3,693 read, 4,443 unsure, 0
declined). The 2026-10-01 sweep at 46436b3 had 4,019 confident and 994 declined.
The rise from the 2026-09-04 survey's 3,868 confident files to that 4,019 has one cause, traced per file
over all 1,385 csv/tsv files: all 138 that rose did so between 2026-09-04 and 2026-09-08,
each losing exactly the doubt "nearly every column typed as text", which the September
audit restricted to files whose column names tdy had to invent (`!named_by_file`), and no
file's confidence has moved since.
`OxfordIHTM/messy-data`, which is purpose-built to be hard, lands at 50-75% confidence with
accurate notes, which is the documented tier-2 boundary rather than a defect.

## The one rule

**tdy never silently produces a wrong value.** Ambiguity resolves to the right answer or a
loud error naming the row — never a plausible wrong number. Most of the non-obvious code
exists to hold that line, and a change that trades it for convenience is a regression even
if every test passes. Concretely: thousands separators must group in threes (only when the
separator could also be a decimal point), `%Y` demands four digits (and a `%y` century
is chrono's 1970–2069 window unless `year_pivot` declares another — re-centred on the
parsed date, never by rewriting the string — and a `%y` member waits on review either
way), ambiguous date orders drop confidence below the escalation threshold, leading-zero
and oversized integers stay text, money becomes `decimal`, and a decimal value with more
fractional digits than the declared scale is refused unless the target column declares
`round = 'half_away'` (`spec::Rounding`; a sniffed sidecar's unset `round` still means
half-away, with its note), and a JSON number keeps its value, and its written digits wherever
a double could not hold them or would print them in exponent form (`-0` is still `-0.0`, `1E+2`
still `100.0`).

## Architecture

Data flow for `tdy query`:

```
SQL text ──tokenize──► provider::prepare_specs (async pre-pass, per messy() path)
   (sqlscan)              │  sidecar::load → Fresh? done
                          │  else sample::build (head+tail only) → sniff::sniff
                          │       confidence < threshold && backend != none → infer::infer_spec
                          │  check_spec = validate() + dry_run, then sidecar::save (atomic)
                          ▼
DataFusion planning ──► provider::MessyFunc::call (SYNC, cached per path)
                          └─► engine::execute_batches → MemTable (64k-row batches, N partitions)
```

Things that only become clear from reading several modules:

- **`spec.rs` is the single source of truth.** The same structs are (a) what the engine
  deserializes from a sidecar, (b) what `schemars` turns into the JSON Schema used for
  constrained decoding, and (c) `deny_unknown_fields` so a hallucinated field produces a
  precise error for the retry loop. `validate()` is a real gate, not a formality: **anything
  the executor would otherwise discover by panicking belongs there as a message**, because a
  sidecar is hand-editable and therefore untrusted input. Adding a transform or dtype means:
  variant in `spec.rs` → arm in `engine::apply_transforms`/casting → `validate()` rule → the
  schema updates for free.
- **The sniffer derives its columns from the post-transform header.** `sniff::finish()` is
  the only place `ColumnSpec`s are built, and it reads `table.header` *after* the transforms
  have been applied to the probe table. That is what makes "the sniffer can never emit an
  unexecutable or mis-mapped spec" structural rather than aspirational — the old code guessed
  from the raw header, and two columns named `Betrag` silently both read the first one.
  Don't reintroduce a second notion of what the columns are called.
- **Sync/async split is load-bearing.** `TableFunctionImpl::call` runs inside SQL planning, so
  inference lives in `prepare_specs`, which finds `messy('path'[,'hint'])` with `sqlscan`
  (a small SQL tokenizer — comments and string literals are not file references) before
  planning. `--frozen` = skip the pre-pass and error on an absent/stale sidecar. Anything slow
  or networked must go in the pre-pass, never in `MessyFunc`.
- **`numfmt` decides separators by shape, not by trial.** "Try each convention, keep the first
  that parses" is what turned `1,5` into `15`. `numfmt::infer` accepts a convention only if
  every value is consistent with it, reports `ambiguous` when nothing in the column settles it,
  and `check_grouping` is what the executor uses to turn a wrong spec into an error.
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
- **Deliberate omissions:** no drop/rename transforms (the `columns` list is the only
  projection — `remove_empty` drops *rows* whose every cell is empty and nothing else; an
  all-empty column gets a sniffer note telling you to leave it out of `columns`), no locale tables (literal `replace` pairs in the sidecar), no named timezones
  (fixed offsets only — DST cannot be guessed from a value).
- **`infer.rs`** puts the JSON Schema in the *prompt*, not only in
  `response_format`. Verified against OpenRouter: OpenAI's strict mode rejects a
  schema of this shape (12 violations of its subset — optional properties absent
  from `required`, `oneOf`, nesting depth), and a non-strict schema is advisory,
  so models invented fields (`locale`) or omitted required ones (`pattern`) until
  the contract was stated outright. It targets two wire formats with one schema:
  OpenAI-compatible
  `response_format` with a weakening ladder (`json_schema` → `json_object` → none;
  `strict:false` because the schema uses `$ref`), and an Anthropic forced tool call.
  Transport failures retry the same prompt; *spec* problems go back to the model as text.
  Bump `PROMPT_VERSION` when changing the prompt — it is recorded in sidecar provenance.
  A schema change (a new transform or `ValueParsing` field) counts as a prompt change,
  since the schema is pasted into the prompt.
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

  Measured `count(*)`: 140 MB / 3M-row CSV 1,676 -> **86 MB**; 190 MB / 2M-line nginx log
  1,376 -> **98 MB**; 987 MB / 21M-row CSV refused -> **88 MB**; 134 MB / 1,000-column CSV
  4,156 -> **114 MB**; 138 MB / 1.5M-record NDJSON 2,128 -> **78 MB**. Memory does not track
  file size or width any more.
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

## Performance

Measured on a 141 MB / 3M-row CSV (release build), before → after the hardening pass:

| | before | after |
|---|---|---|
| `sniff` (16 KB sample + a whole-file type check) | 6.04 s, 1.20 GB RSS | **5.9 s, 55 MB** |
| `sniff --quick` (sample only, no type check) | — | **0.22 s, 24 MB** |
| `count(*)` over the whole file | 6.79 s, 1.40 GB | **2.96 s, 87 MB** |
| same file referenced twice | 2 full parses | 1 (cached, under 64 MB) |

The type check is a full read, which is the point of it — the sample lies (see
`testdata/late_surprise_*`). It costs ~0.3 s on top of the parse when nothing fails.
When something *does* fail, `stream::analyse` locates the offending rows by halving
rather than by asking once per row: a 22 MB export with a few bad cells in several
columns went from 21 s to 0.86 s, with identical rows and counts in the message.

The `count(*)` figure is the streaming executor; `TDY_NO_STREAM=1` on the same file is
3.13 s / 1,676 MB, which is what the materialising path still costs for the formats that
cannot stream.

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

## Test layout

The suites of the later slices are described with their slice above (`conform`, `fit`,
`dataset`, `draft`, `frame_proposer`, `mcp`, `console`, `regions`, `profile`, `records`,
`json_numbers`, `plans`; `tdy-tui/tests/` for the workbench). The older ones:

- unit tests beside the code (328) — `numfmt`, `sqlscan`, `detect`, `spec::validate`, casting,
  `xlguard`'s ODS geometry scan (which is pure-function over a string, so it is tested there
  rather than through a fixture)
- `tests/e2e.rs` — the canonical messy-Excel fixture and SQL end to end
- `tests/formats.rs` — what each extraction/transform *means*, with hand-written specs
- `tests/regression.rs` — one test per defect ever found, written against the **correct**
  behaviour rather than the observed one
- `tests/fixtures.rs` — exact values read from the committed hard fixtures (sums, encodings,
  row counts, dtypes). `adversarial.rs` proves nothing crashes; this proves the answers are
  right, which a parser returning nothing would also satisfy
- `tests/streaming.rs` — the specification of `stream`: not a list of cases but *equality*
  with `engine` over every text fixture (delimited, `lines`, and `fixed_width` against the
  committed reports with the character offsets generator 04 documents), plus the batch-boundary cases a chunked
  pipeline gets wrong (a `fill_down` carry crossing 65,536 rows, a `skip_rows` tail the
  reader has not reached yet, `unpivot` making output rows outnumber input ones)
- `tests/adversarial.rs` (~120 s alone, more under a parallel run) — sweeps every fixture in `testdata/`: never panic, never hang, and
  anything sniffable must be queryable and reproducible under `--frozen`. It picks up new
  fixtures automatically. Note it runs the binary with output to *files*, not pipes: a
  100k-column sidecar is megabytes, and an undrained pipe deadlocks at 64 KB.

## Fixtures

`assets/` follows the same rule as `testdata/`: everything but `assets/gen_logo.py` is
generated (`python3 assets/gen_logo.py`, stdlib-only, byte-deterministic) — edit the pixel
definitions in the script, never the SVGs/PNGs. The README references the logo SVGs by
absolute raw-GitHub URL on purpose: the published crate excludes `assets/`, and crates.io
renders the same README.

`testdata/` is generated, never hand-edited — `python3 gen_fixtures.py`. Each generator in
`testdata/gen/` owns a disjoint set of files and documents in its docstring what each file
stresses. `10_declared_size.py` is the odd one out: two of its three files are *meant* to be
refused, and the third is the control proving the refusal does not catch ordinary documents.
`11_drifting_exports.py` is the other: it generates a *pile* rather than a file — twelve
monthly exports that disagree with each other, plus the target that declares what they should
all become. It is the corpus `tdy fit` will be judged on, and three of its twelve files
(Rappen, two-`Betrag`, no-region) exist to be **refused**. Its ground truth is the sum
57'340.00 over the nine that may join. `testdata/large/` is gitignored (perf fixtures, generated on demand).
`tests/e2e.rs::umsatz_spec()` is the hand-written reference spec for `umsatz.xlsx`.
`15_audit_defects.py` is the 2026-09-03 corpus audit's own regression corpus — the three
fixtures its defect fixes reference (`torn_tail_utf8.csv`, `xl_cell_newline.xlsx`,
`xl_money_siblings.xlsx`), committed ad hoc while fixing them and consolidated here so they
regenerate byte-identically like every other fixture, rather than living only as committed
bytes nothing can reproduce.

Generators need `openpyxl` (xlsx/xlsm), `xlwt` (the only pure-Python BIFF8 writer, for
`.xls`) and **`lxml`** — nothing imports lxml, but openpyxl serialises through it when it is
installed and through ElementTree when it is not, and the two disagree (`<tag/>` vs
`<tag />`), so its absence silently rewrites every `.xlsx` in the tree. `09_legacy_formats.py`
skips the `.xls` files with a notice rather than failing if xlwt is absent, and writes its
`.ods` files with stdlib `zipfile`.

Anything that writes a zip must pin entry timestamps *and* patch `dcterms:modified` —
openpyxl rewrites that at save time whatever `wb.properties` says. Getting this wrong is not
cosmetic: it stales the blake3 fingerprint in every sidecar pointing at the file. `umsatz()`
in `gen_fixtures.py` and `08_adversarial.py` both had it wrong until it was fixed; the check
is `python3 gen_fixtures.py` twice and `git status` clean.
