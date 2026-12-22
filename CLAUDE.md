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
cargo test --workspace --lib --tests     # what CI runs (there are no doc-tests)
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

Rust ≥ 1.89 (DataFusion 46), a floor set by calamine 0.40 — 0.39 is the first line patched for
RUSTSEC-2026-0628 and the first to need 1.89; reqwest → url → icu_* alone would allow 1.88 —
checked in CI (zip 9 is still locked at 9.7.x). `[profile.dev] debug = false` is deliberate (slow builds) —
flip it locally when you need a debugger, don't commit it.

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

## Where the detail is

Each file in `.claude/rules/` loads by itself when you open a source file it names. **A search
does not load it, and a feature often starts in another file: read the row's rule before changing
that feature.** They hold what is load-bearing and what was got wrong first.

| Working on | Code | Read (`.claude/rules/`) |
|---|---|---|
| Planning a file onto a target, frames, the model's frame | `fit.rs` | `planner.md` |
| The DDL, conformance, the lock, drift, `dataset()` | `target.rs`, `conform.rs`, `lockfile.rs`, `dataset.rs` | `target-and-lock.md` |
| `epoch`, `year_pivot`, `na_values`, `whitespace`, `encoding`, `format`, `from = 'file_name'`, list items | `target.rs`, `fit.rs`, `conform.rs` | `target-options-values.md` |
| `from = 'header'`/`'cells'`, `sheet`, `ranges`, `header_rows`, section labels, notes under a table, the header search | same | `target-options-shape.md` |
| Workbook sheets and stacked tables as members, the magnitude check | `member.rs`, `report.rs`, `sidecar.rs`, `magnitude.rs` | `members-and-regions.md` |
| `plans = 'lock'`, "what is this member's spec?" | `plans.rs` | `plans-in-the-lock.md` |
| `PileReport`, `--json`, the MCP server and its confinement | `report.rs`, `mcp.rs`, `commands.rs` | `report-and-mcp.md` |
| `tdy draft` | `draft.rs` | `draft.md` |
| Extraction, transforms, streaming, sampling, type verification, limits, compressed files | `engine.rs`, `stream.rs`, `sniff.rs`, `provider.rs`, `fileio.rs`, `xlguard.rs` | `execution.md` |
| JSON records, pointers, number fidelity | `jsondoc.rs`, `numfmt.rs` | `json.md` |
| The model backend and its prompt | `infer.rs` | `inference.md` |
| `tdy profile` | `profile.rs` | `profiling.md` |
| The console, the workbench, remedies | `src/console/`, `tdy-tui/` | `console-and-workbench.md` |
| Fixture generators, logos | `testdata/gen/`, `assets/` | `fixtures.md` |
| The corpus, Pollock, the paired-files study | `scripts/`, `results/`, `tests/corpus.rs` | `evaluation.md` |

Design pages are in `docs/design/`; timings and sweeps in
`docs/design/2026-12-17-measurements.md`. New detail about one feature belongs in its rule file,
not here.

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

The target layer's stance, learned the hard way from its own review: **anything a target declares
that tdy would not enforce is refused, not widened** — `SMALLINT`, `VARCHAR(n)`,
`TIMESTAMP(3)`, table-level constraints, a second statement in the file, an option set twice.
Unquoted identifiers fold to lowercase as SQL folds them (and as `sniff::sanitize` does), or a
target written the natural way could never match a column tdy produces. A zoned timestamp is
declarable via `WITH (timezone = '+02:00')`, because the offset is part of the Arrow type and
a spec carrying one would otherwise be unable to conform to anything a target can say.

**The review gate** is the sharpest line here: `fit::review_reasons` finds steps whose
acceptance rests on a *judgement* rather than a proof, `Member { review, accepted }` records
them, and `dataset()` refuses an unaccepted one. Everything the planner does is mechanically
checked and none of it can establish that a column of integers is francs rather than Rappen.
An acceptance carries over while the member's bytes and the declaration are unchanged — asking
the same question every run would train people to answer without reading — and drift expires
it, because it was about those bytes.

`docs/design/2026-09-05-munging-taxonomy.md` is the survey the shape slice's gaps came from:
110 operators, one canonical name each with every other system's synonyms, and a
verdict per operator. Read it before concluding tdy is missing something — and
before concluding it is not.

## Rules that cross modules

What a target may say is spread over five modules, and leaving one out is how a declaration comes
to be ignored in silence. A new target option needs all of these:

1. **Parse** it in `target.rs`, refusing what could not be enforced: set twice, or beside an option
   it contradicts. `fit` never infers it; undeclared, the gap or a note names the option instead.
2. **Hash** it into `lockfile::target_hash`, only when declared, so existing locks keep their
   proofs. (`plans` is storage, not meaning, and is not hashed.)
3. **Enforce** it in `conform.rs` with a `Mismatch`, so a hand-edited sidecar cannot contradict it.
   That is also what re-plans tdy's own sidecars when the declaration changes.
4. **Handle retraction** in `report::fit_pile`: a plan made under an option since removed often
   still conforms, so a tool-written one has to be recognised and planned again.
5. **Settle the review**: a reading no value can prove is a reason in `fit::review_reasons`, and
   `review_reasons_of` drops it only when the target declares exactly that reading.

A change to `spec.rs` changes the schema in the model's prompt: bump `infer::PROMPT_VERSION`.
A spec must give the same answer on both executors, `stream` and `engine`; `tests/streaming.rs`
holds them equal.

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
- **The session is one partition** (`provider::session_confined`, the only place a
  `SessionContext` is made). DataFusion's default of one per core repartitions above the
  single-partition scan and merges the branches as they finish: a filter's rows came back in
  arrival order and a float `sum` changed its last digits from run to run. Do not raise it for
  speed; a `UNION ALL` of several scans is the one shape it does not cover.
- **Sync/async split is load-bearing.** `TableFunctionImpl::call` runs inside SQL planning, so
  inference lives in `prepare_specs`, which finds `messy('path'[,'hint'])` with `sqlscan`
  (a small SQL tokenizer — comments and string literals are not file references) before
  planning. `--frozen` = skip the pre-pass and error on an absent/stale sidecar. Anything slow
  or networked must go in the pre-pass, never in `MessyFunc`.
- **`numfmt` decides separators by shape, not by trial.** "Try each convention, keep the first
  that parses" is what turned `1,5` into `15`. `numfmt::infer` accepts a convention only if
  every value is consistent with it, reports `ambiguous` when nothing in the column settles it,
  and `check_grouping` is what the executor uses to turn a wrong spec into an error.
- **Deliberate omissions:** no drop/rename transforms (the `columns` list is the only
  projection — `remove_empty` drops *rows* whose every cell is empty and nothing else; an
  all-empty column gets a sniffer note telling you to leave it out of `columns`), no locale tables (literal `replace` pairs in the sidecar), no named timezones
  (fixed offsets only — DST cannot be guessed from a value).

## Test layout

The suites of the later slices are described with their feature in `.claude/rules/` (`conform`, `fit`,
`dataset`, `draft`, `frame_proposer`, `mcp`, `console`, `regions`, `profile`, `records`,
`json_numbers`, `plans`; `tdy-tui/tests/` for the workbench). The older ones:

- unit tests beside the code — `numfmt`, `sqlscan`, `detect`, `spec::validate`, casting,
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
- `tests/readme.rs` — runs the README's examples. A block fenced ```` ```sh ```` is run and the
  plain block under it must be lines tdy prints, in order; ```` ```bash ```` is shown only. The
  quick start's `tdy> ` blocks are replayed in the console. Rows come back in scan order (the
  session is one partition); only a `UNION ALL` of several scans needs `ORDER BY` to be shown
- `tests/adversarial.rs` (~120 s alone, more under a parallel run) — sweeps every fixture in `testdata/`: never panic, never hang, and
  anything sniffable must be queryable and reproducible under `--frozen`. It picks up new
  fixtures automatically. Note it runs the binary with output to *files*, not pipes: a
  100k-column sidecar is megabytes, and an undrained pipe deadlocks at 64 KB.

## Fixtures

`testdata/` and `assets/` are generated, never hand-edited: change the generator in `testdata/gen/`
(or `assets/gen_logo.py`) and run it. A generator must be byte-deterministic, or it stales every
fingerprint that points at its files; `fixtures.md` has the zip and `lxml` traps.

## What git ignores

`.gitignore` carries two rules worth knowing before writing a file. The manuscript lives in
a repository of its own, and `paper/`, `literature/`, `gap_reports/`, `review_reports/`,
`skeleton_reports/` and `.paperblueprint/` are ignored here as a guard — a review command's
report written in this repo is never versioned. And `results/` is an **allowlist**: a new
run output is untracked until its path is named there (and in `results/README.md`); the
Prolific records in `results/labeling/` carry participant ids and stay out.
