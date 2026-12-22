---
paths:
  - "src/fit.rs"
  - "tests/fit.rs"
  - "tests/frame_proposer.rs"
---

# The planner: `fit`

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

**Slice 4 is in.** `ValueParsing::decimal_shift` moves the decimal point on the *digit string*
(`engine::shift_decimal_point`) — never `* 0.01`, because the only reason it exists is money
and a float would reintroduce the error `decimal` was chosen to avoid. `validate()` refuses it
on non-numeric columns and refuses a positive shift on an integer one (it would produce a
fraction the column cannot hold).

It is never inferred. The planner refuses the Rappen file; a human writes that spec by hand in
the sidecar and marks it `method = "manual"`, which `tdy fit` then leaves alone — but still
proves, with conformance and a dry run, exactly as it proves a planned one.

**Constants and declared-absent columns are in.** `Transform::Constant` adds a column the
file does not have (`""` = nulls); it may only add, never shadow, and it is never inferred.
The split that matters: a target column declared `if_missing = 'null'` (nullable only,
refused otherwise) lets the planner null-fill a file that lacks it with a note and **no
review** — the declaration in the reviewed `.tdy.sql` is the authorisation — while a
hand-written constant *value* ("November is all Ticino") is data the file never contained
and gates behind `--accept` exactly like `decimal_shift`. `if_missing_null` is part of
`target_hash`, so declaring or retracting a fill voids the proofs.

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
