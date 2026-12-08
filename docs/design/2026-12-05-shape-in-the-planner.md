# Shape in the planner: a target that is long where the file is wide

*Design, 2026-12-05. Status: **step 1 (declared unpivot, §3) is built**, on
`shape-in-the-planner`; §10 records where building it changed this page.
Steps 2 and 3 (transposed frames, pivot) are proposed and not built. Follows
`2026-08-30-target-schema.md` (the planner) and `2026-09-06-shape-slice.md` (the
operators). Section 8 lists what is undecided; §9 is the corpus count.*

## 1. Why

`fit` composes a frame and a binding. It finds the delimiter, the sheet, the
title rows and the header, then binds each declared column to one column of the
file and checks its type. It never changes the table's *shape*. Every shape
operator in `spec.rs` — `unpivot`, `transpose`, `split_column` — is written by
hand in a sidecar and marked `method = "manual"`.

So the promise "declare the table you want" holds only while the file already
has that table's shape. Three ordinary cases fall outside it:

| The file | The target | Today |
|---|---|---|
| `Kanton; 2021; 2022; 2023` | `kanton, jahr, umsatz` | `jahr` and `umsatz`: "no column of this file binds" |
| `Kennzahl; 2021; 2022` over `Umsatz; 100; 120` | `jahr, umsatz, kosten` | the same, for all three |
| `kanton; quarter; betrag` | `kanton, q1, q2, q3, q4` | refused, correctly diagnosed (`long_form`), "tdy has no pivot" |

The shape slice's page already said `fit` *may* act on these, "because `fit` is
handed a declaration saying what the answer must look like, and that turns a
guess into a search with a checkable result" (its D1, D2). That half was never
built. This page is that half.

What makes it more than wiring: a reshaping that is wrong still parses, types
and conforms. The gate that protects every other plan — `schema_of(spec)`
equals the declared schema — says nothing about whether the cells under `2021`
are revenue. Each section below therefore states what is **proved** and what is
only **declared**.

## 2. Decisions

### D1 — one shape step per plan, tried only after the upright reading fails

The planner tries a shape only when the file read as it stands leaves declared
columns unbound (`Gap::NoCandidate`), and it tries exactly one: unpivot, or
transpose, or pivot. It never searches compositions (transpose then unpivot,
unpivot then `split_column`). A file that needs two steps gets the gap report
and a hand-written sidecar, as today.

The reason is the size of the search. One step has a handful of candidates,
each checkable; two steps multiply them, and "exactly one candidate fits" stops
being evidence when the candidates number in the dozens.

A file that fits upright is never reshaped. Nothing changes for any pile that
fits today.

### D2 — wide to long is a declared reading

A target says which column comes from the header and which from the cells:

```sql
CREATE TABLE umsatz (
  kanton TEXT NOT NULL,
  jahr   INT  NOT NULL OPTIONS(from = 'header'),
  umsatz DECIMAL(12,2) OPTIONS(from = 'cells')
);
```

Undeclared, `fit` never unpivots. This is the rule `year_pivot` and `epoch`
already follow — a declaration authorises a reading — and the reason is the
same one: no value in the file establishes it. In a wide file the name `umsatz`
appears nowhere. The cells are numbers under years; that they are revenue is
something only the declaration says.

Declared, the options are a *fallback*, not a requirement. A long member that
has `Jahr` and `Umsatz` columns binds by name as it does today; the options
apply only to a member where both columns are unbound. One target can then
cover a pile that changed layout half way through.

Both options must appear together, each at most once per target, and both are
part of `target_hash`.

### D3 — a declared unpivot carries a note and no review

Recommended, and the first open question (§8.1). The precedent is exact:
a declared `epoch` binds with a note, and a hand-written one waits on a person.
So:

- a planned unpivot under a target that declares it: note, no review;
- any `unpivot` in a spec the target does not declare for those columns: a
  review reason (`review_reasons_for`), as any `epoch` is.

The second line changes behaviour. A hand-written unpivot sidecar that joins a
pile silently today will wait for one `--accept`, or for the declaration. The
epoch change on 2026-10-02 did the same and for the same reason.

### D4 — transposition is a frame, settled by elimination

A transposed file needs no new syntax. After the flip its first column is the
header, so the declared columns bind **by name** — the file's own spelling,
through `header_origin`. That is the difference from D2: the file states which
row is `Umsatz`.

It is therefore one more candidate for `fit_by_elimination`, beside sheets and
JSON record arrays, under three conditions:

- the target binds by name (`Target::names_a_column`); a positional `col_N`
  target would "fit" either orientation by position alone;
- the upright reading failed with `NoCandidate` gaps only;
- the table is whole (`truncated` is false) and within `[limits]`, since a
  transpose materialises.

The plan carries the note "read transposed: the declared columns are the labels
of the first column" and no review.

### D5 — long to wide is possible because the target lists the keys

The shape slice kept `pivot` out because `schema_of` could not know the output
columns without reading data. With a target it can: the declared columns *are*
the key list. A `Transform::Pivot` that names its keys has a schema over zero
rows like every other transform.

This is the largest piece and the only new operator. It is last in the order of
work and may deserve its own page (§8.4).

### D6 — `split_column` stays a proposal

Choosing a delimiter and deciding which part is `first_name` is a judgement the
shape slice already ruled on (its D3). This page adds nothing to the planner
for it. `--propose` may list candidate splits; binding one is a person's edit.

## 3. Wide to long

### 3.1 When it is tried

After `bind`, on the upright frame, all of these hold:

1. the target declares one `from = 'header'` column (the **key**) and one
   `from = 'cells'` column (the **value**);
2. both are `NoCandidate`, and no other declared column is, except ones
   `if_missing = 'null'` fills;
3. the frame promoted a header.

### 3.2 Which columns are unpivoted

The file's columns divide into three sets:

- **claimed** — bound by a declared column. These are the `id_columns`.
- **value columns** — unclaimed, and the header cell reads as the key's type.
  The check is `engine::build_column_at` over the header cells, the executor's
  own function, with the key column's declared options (`matches` globs do not
  apply; `date_order`, `year_pivot` and `round` do).
- **left out** — unclaimed, header does not read as the key. Named in a note
  (`not unpivoted: "Total", "Bemerkung"`), exactly as an undeclared column is
  left out of any plan.

Refusals, each a `Gap` with its remedy:

- fewer than two value columns — one column is a rename, not a wide table;
- two header cells that read as the same key (`2021` and `2021 `, or `1.2.21`
  and `01.02.2021` under one date format): the output would hold two rows per
  key and nothing says which is meant;
- a value cell that does not read as the value column's type: `Untypable`,
  naming the column *and* the header it sits under;
- a null cell under a `NOT NULL` value column, naming the row. Under a nullable
  one the row is kept with a null. There is no `values_drop_na`: dropping rows
  is the data loss the design refuses.

The "left out" rule is the one that can hide something. A column headed
`2021 (prov.)` does not read as `INT` and is left out with a note, where a
person would have wanted it. The note is the defence; §8.2 asks whether it
should be a review reason instead.

### 3.3 The plan

```toml
[[spec.transforms]]
op = "unpivot"
id_columns = ["Kanton"]
value_columns = ["2021", "2022", "2023"]
variable_name = "jahr"
value_name = "umsatz"
```

`variable_name` and `value_name` are the target's own column names; a collision
with a claimed header is the existing `validate()` refusal. `value_columns` is
the literal list — the taxonomy noted that a literal list is "fine for a
planner", and it means a new year column in next month's export is drift, a
refit and a visible diff, not a silent extra year.

Nothing new is needed in either executor. `unpivot` is already the last stage
`stream` accepts, so a planned wide member streams.

### 3.4 Undeclared

`fit` does not try. When the two-unbound shape is there and two or more
unclaimed headers read as one of the unbound columns, the gap names the option,
as a `%y`-only column names `year_pivot`:

```
`jahr` (INT): no column of this file binds
    but 3 header cells read as INT: "2021", "2022", "2023"
    if this file is wide, declare it:
      jahr   INT OPTIONS(from = 'header')
      umsatz DECIMAL(12,2) OPTIONS(from = 'cells')
```

`tdy draft` never writes the options. A wide pile drafts as it does today, one
column per year, and gains a NOTE naming the long declaration — the sniffer's
`note_reading_layout` already recognises the shape.

## 4. Transposed files

The candidate is the sniffer's frame with `transpose` put first and its
`skip_rows`/`promote_header` re-derived on the flipped table (a title row above
the upright table is a title *column* after the flip, so the frame cannot be
reused as it is).

`fit_by_elimination` then does what it does for sheets. Upright was tried and
failed, so the transposed candidate is the only one left: it fits and is the
plan, or it fails and the report is whichever frame bound more declared columns
(`FrameCandidates::ranked`, ties to upright).

"Proved by elimination" is accurate here only because upright was tried first.
A file that fits upright is never tried transposed, so the note must not claim
two orientations were compared when one was.

## 5. Long to wide

```toml
[[spec.transforms]]
op = "pivot"
id_columns = ["kanton"]
key_column = "quarter"
value_column = "betrag"
keys = [["Q1", "q1"], ["Q2", "q2"], ["Q3", "q3"], ["Q4", "q4"]]
```

The planner already finds the key column: `long_form_holders` names the file
column whose values are the declared names, through `bind`'s own ladder. What
is left to settle is the value column, and that is by elimination — the one
unclaimed column that reads as the declared type of every pivoted column. Two
that do (`betrag` and `menge`) is an ambiguity naming both.

The operator's rules, each of which is where a pivot goes quietly wrong:

- two rows with one id tuple and one key: an error naming both rows. Never
  "last wins", never a sum;
- a key value the list does not hold (`Q5`, `Total`): an error naming the row.
  Ignoring it drops data. A declared `on_other = "drop"` could come later;
- an id tuple with no row for some key: null, so a `NOT NULL` pivoted column
  refuses it naming the tuple;
- the pivoted columns must share one declared type, since they share one
  source column;
- output order is the first appearance of each id tuple, for `--frozen`.

It cannot stream: the last row of the file can complete the first output row.
`can_stream` returns false and `[limits]` bounds it, as for `transpose`.

No declaration is asked for. The key values bind by name against the declared
columns, which is what the file itself says, and a pivot that binds the wrong
value column is caught by the ambiguity rule or not reachable. §8.3 asks
whether that is enough.

## 6. What it touches

- `src/target.rs` — the `from` option, its pairing rule, `target_hash`.
- `src/fit.rs` — three `Gap` variants (too few value columns, duplicate key,
  the undeclared-wide hint), the unpivot planner beside `bind`, the transposed
  candidate, `review_reasons_for`'s unpivot rule.
- `src/spec.rs`, `src/engine.rs` — `Transform::Pivot` and its `validate()`
  rules (slice 3 only).
- `src/report.rs`, `tdy-tui/src/remedy.rs` — a `Problem` kind for the hint,
  and a remedy that writes the two `OPTIONS` into the target as a shown diff.
- `src/draft.rs` — the NOTE.
- `src/infer.rs` — nothing. The frame proposer stays a frame proposer; whether
  a model may propose a shape is §8.5.
- `PROMPT_VERSION` moves when `Transform::Pivot` enters the schema.

## 7. Order of work

Each step ends green and is useful alone.

1. **Declared unpivot** (§3): target option, planner, gaps, the review rule for
   undeclared unpivots, draft's NOTE.
2. **Transposed frame** (§4).
3. **Pivot** (§5): operator first, with executor tests; planner second.

Fixtures: a generator `21_wide_piles.py` writing a pile in the pattern of
`drifting_exports/` — long and wide members of one dataset, with a known sum,
plus members that exist to be refused: a duplicated year header, a wide file of
two measures (`Umsatz 2021; Kosten 2021`), a `Total` column, a blank under a
`NOT NULL` value. `tests/fit.rs` asserts the sum, because a planner that
unpivoted the wrong columns would still conform.

## 8. Open questions

1. **Is a declaration enough for the measure's identity?** D3 says yes. The
   case against: a pile of by-name files refuses a costs export that strays
   into a revenue glob, because `umsatz` binds nothing. A pile of declared-wide
   files accepts it — plausible numbers under the wrong name. A stricter rule:
   the member waits on review unless the file itself names the measure (the
   value column's name or a `matches` alias in its title rows, sheet name or
   file stem). That costs one `--accept` per unnamed member and asks a question
   whose answer is usually yes, which the review gate's own history warns
   against.
   **Ruled 2026-12-05: the declaration is enough.** Step 1 stays as built —
   a note and no review.
2. **Left-out columns: note or review?** §3.2 leaves out a column whose header
   does not read as the key, with a note. `2021 (prov.)` is the case where the
   note is not enough.
   **Ruled 2026-12-05: a note.** The question would be asked of nearly every
   wide file and answered yes.
3. **Does pivot need a declaration?** §5 argues the key names are the file's
   own statement. The value column is still chosen by type alone when only one
   candidate exists.
4. **Is pivot part of this page?** It is a new operator with its own failure
   modes and no corpus evidence yet (§9). Slices 1 and 2 stand without it.
5. **May the model propose a shape?** Not here. A proposed frame is already
   gated behind review; a proposed unpivot under an undeclared target would be
   a judgement stacked on a judgement.
6. **`from` as the option name.** `source_name` uses `from` in a sidecar for a
   different list of values. `shape = 'key' | 'value'` avoids the overlap and
   reads worse.
7. **Headers in two rows** (`2024 | Q1`). `promote_header` joins them into
   `2024 Q1`, which reads as no single key. Two `from = 'header'` columns with
   a split is the natural extension and is D1's "two steps". Out of this page;
   the taxonomy measured 94 of 3,712 CSVs with such headers.
8. **Several sheets that each need a ruling.** One is read (§9.3, Gap A);
   two or more are refused, naming them. Making each a sheet member with its
   review, as several fitting sheets become members, would let `exclude` pick
   — and would union ttb's three measures into one column for whoever accepts
   three "were those lines data?" questions without noticing the sheets
   differ. Not built.
   **Ruled 2026-12-07: the target names the sheet instead.**
   `WITH (sheet = '<name>')` makes that sheet the only one read, in every
   workbook of the pile; one without it is refused, listing its sheets. It is
   enforced by `conform` and part of `target_hash`. The ttb original under
   `sheet = 'Taxable Bottles and Cans'`: 612 rows, sum equal to a Python
   pass, one review (the `total` line). An exact name only; a pile whose
   workbooks name the sheet differently needs a pattern, not built.

## 9. The corpus count

Counted 2026-12-05 from the tracked sweep
`results/corpus_sweep/corpus_csv_confidence_2026-10-01.tsv`, which records every
sniffer note for the corpus's 1,385 CSV and TSV files: the wide-layout note
(`note_reading_layout`) fires on **two** —
`tidytuesday/…/2024-02-06/heritage.csv` (`country, 2004, 2022`) and
`datascience_box/…/lab-06/data/instructional-staff.csv` (`faculty_type, 1975, …,
2011`). Both want unpivot, neither transposition.

Both fit under a hand-written declared target with step 1 as built, unedited
and with no sidecar: heritage as 6 rows summing 55, instructional-staff as 55
rows summing 1100.3, each equal to a Python pass over the file.

What that count does not cover: workbooks (the sweep file is text formats
only, and official-statistics workbooks are where period headers are most
likely), files whose period headers the note's own signature misses (it wants
nearly every column to be a period label), and long files under a wide target,
which nothing counts.

By the rule this section set before the count — single digits outside
workbooks — step 1 stands on the user's own piles rather than on the corpus,
and **steps 2 and 3 wait** for a file that needs them.

### 9.1 The workbooks (counted 2026-12-05)

The corpus's 221 xlsx, xlsm and xls workbooks (424 sheets) were sniffed whole
in scratch copies, and every sheet again as a CSV export of its first 300 rows.
**The wide-layout note fires on none of them.** A scan of each sheet's first 40
rows for a row at least half made of period labels (`2008`, `2004-05`,
`2018-Q3`) finds 22 sheets in **8 workbooks**: `us_avg_tuition`,
`ttb_brewery_state_2008-2019` (3 sheets), `Electricity_generation_statistics_2019`
(2), `WealthDistribution`, `WealthbyRaceoverLifetime`, `h08`,
`infrastructure-data-may-2020` (10) and `2021_utility-scale_solar_data_update_0`
(3). So wide tables are about one workbook in thirty against one text file in
seven hundred, and the sniffer's note does not see them.

Two were tried under a declared target, unedited and with no sidecar:

- `us_avg_tuition.xlsx` (`State | 2004-05 | …`, header on row 1) **fits** with a
  `TEXT` key and twelve `keys`: 600 rows, sum 4,739,557.019, equal to a Python
  pass over the sheet.
- `ttb_brewery_state_2008-2019.xlsx` is **refused**. Its header (`STATE | 2008 |
  …`) is row 8, under six title rows and above a blank row; the sniffer frames
  the sheet with `AK | 2067.69 | …` as the header, so no cell reads as a year.

What the count says about the order of work: the workbooks that are wide need
neither transposition nor pivot. They need the **frame** — a header row of
values under a title block, often cut from its body by a blank row — which is
the case §10's header retry handles only for a headerless first row. Extending
that retry (under a declared wide reading, try as header each leading row in
which two or more cells read as the key's type, and keep one only if the whole
plan passes) is the next build this evidence supports. Steps 2 and 3 still
wait.

### 9.2 The header search (built 2026-12-06)

Built as §9.1 proposed, with two additions the first run on real files asked
for. A candidate row must also spell a declared column outside the wide pair
(a row of data holds two years as easily as a header does). And the blank-row
split adopts a cut-off header of values for the block below it, through the
same search: without that, the brewery sheet's whole-sheet reading found its
header and then met the footnotes under the table.

`ttb_brewery_state_2008-2019.xlsx`, first sheet saved as a one-sheet workbook,
now fits unedited: 51 states by 7 years, 357 rows, sum 3,791,849.82, equal to
a Python pass. The title rows, the `total` line and the footnotes are runs
nothing reads; the member waits for one `--accept` over them. Two things it
shows:

- **Five of the twelve year columns are left out**, with the note: their
  headers are `2015**` … `2019**`. This is §8.2's case on a real file. The
  ruling stands as a note; a `TEXT` key with `keys` listing all twelve reads
  them.
- **The three-sheet original is still refused.** Sheet expansion admits a
  sheet only when nothing table-shaped is dropped, and each sheet drops its
  `total` line, so the workbook is read as one whole sheet and stops at the
  footnotes. Its sheets are three different measures, so one target could not
  hold them anyway.

### 9.3 The other workbooks (tried 2026-12-06)

Each under a hand-written declared target, scratch copy, no sidecar; every
fit compared with a Python pass over the sheet.

| workbook, sheet | outcome |
|---|---|
| `us_avg_tuition` | fits; 600 rows, sum equal |
| `Electricity_generation_statistics_2019`, Fig 1 | fits, no review; 38 rows (25 non-null), sum equal |
| `2021_utility-scale_solar…`, Capacity Additions | fits in the 30-sheet original, one review (two title lines not read); 253 rows, sum equal |
| `WealthbyRaceoverLifetime` | two block members (average, median), each a review; 44 rows, sum equal |
| `ttb_brewery_state`, first sheet | fits as a one-sheet copy (§9.2); refused in the three-sheet original |
| `2021_utility-scale_solar…`, LevelTen PPA Prices | fits as a one-sheet copy, one review (a deflator row and a second table not read); refused in the original |
| `WealthDistribution` | refused: three footnote lines sit directly under the table, in the first column |
| `infrastructure-data-may-2020`, Avg age priv FA | refused: footnotes directly under the table, and `.....` for a missing value |

Not tried: `h08` (a header in two rows, §8.7) and the infrastructure
workbook's other nine sheets.

What it shows:

- **A blank header cell over the row labels is the common case** (four of the
  eight). It is bound with `matches = 'col_1'`, the name the frame gives a
  blank header cell, and that worked wherever it was tried.
- **Gap A: a sheet that needs a ruling cannot be picked from a workbook with
  several sheets.** `discover_sheets` admits a sheet through its blocks only
  when nothing table-shaped is dropped, because sheet expansion asks nobody.
  A sheet with a `total` line or a second table is therefore not a candidate,
  and the workbook is read as its ranked sheet, whole. Two of the eight stop
  here though the same sheet alone fits with the right question asked.
  **Built 2026-12-07**, narrowly: when no sheet fits outright and exactly one
  holds a table that passes the gates with a question attached, under a
  target that binds by name, that sheet is read and the member carries the
  split's review and a note naming the sheet (`SheetDiscovery::reviewable`).
  The LevelTen sheet now fits from the 44-sheet original (60 rows, sum equal
  to a Python pass, one review). The ttb original is still refused, and
  rightly by this rule: all three of its sheets hold the same layout — three
  different measures — so three sheets ask and nothing says which is meant;
  the refusal now names them. A hand-written sidecar naming `sheet_name` and
  `range` reads one. Open: whether several such sheets should become sheet
  members, each with its review, as several fitting sheets do (§8).
- **Gap B: footnotes directly under the table, no blank row between.** The
  split has nothing to split at and the footnote is a value that does not
  type. Today that is a sidecar with `skip_rows` and a `tail`. Two of the
  eight.
  **Built 2026-12-07**: when a frame fails only on values that do not type,
  the run of one-cell rows that ends the table is cut from the first row the
  plan cannot read, if the whole plan then passes; the member carries a note
  quoting that row and no review, as a one-cell run the split drops asks
  nothing. A frame that fits as it stands is never cut. `WealthDistribution`
  now fits (1,188 rows, sum equal to a Python pass). `Avg age priv FA` is
  still refused: `.....` stands for a missing value there, and a target has
  no option that declares a missing-value token.
  **Built 2026-12-07**: `OPTIONS(na_values = '.....')` on a column declares
  the token (on the `from = 'cells'` column of a wide reading), enforced by
  `conform` and part of `target_hash`. And a frame that fits as it stands
  with a run of one-cell rows at its end, each under a column read as text
  or not read, now says so in a note (`fit::ONE_CELL_ROWS_READ`) — a note
  only, since the rows read and nothing proves they are not data.
  `Avg age priv FA` fits with it: 9,682 rows, 9,588 non-null (94 cells hold
  `.....`), sum equal to a Python pass.

## 10. What building step 1 changed

Recorded here rather than edited into the sections above, so the difference
between the plan and the code stays visible.

- **`keys`, not `matches`, lists the key cells.** §3.2 said `matches` does not
  apply to the key column; the first cut then reused it as the list of header
  cells that are keys. That took `matches` away from the key column in a
  *long* member (`Jahr` for `year`), which a mixed pile needs. The list is its
  own option, `OPTIONS(from = 'header', keys = 'Q1, Q2, Q3, Q4')`, valid only
  beside `from = 'header'` and part of `target_hash`.
- **A TEXT key must list its keys.** Every header cell reads as text, so an
  unlisted text key would unpivot every unclaimed column, a `Total` beside the
  quarters included, with nothing checked. Refused when the target is parsed.
- **A header of values is not promoted by the sniffer.** `Kanton;01.02.2021;…`
  over numbers is read as data ("every column it heads holds the same kind of
  value it does"), so nothing bound and the wide reading was never reached.
  Under a declared wide reading and a by-name target, `fit_framed` now retries
  a headerless frame with its first row promoted, and keeps that reading only
  if the whole plan passes; the plan carries a note saying so. Condition 3 of
  §3.1 is met by that retry, not assumed of the sniffer.
- **Duplicate keys are compared as typed values**, built by
  `engine::build_column_at`, so `1.2.2021` and `01.02.2021` are one key.
- **The left-out note is shown in the pile report**, not only kept in the
  sidecar (`fit::NOT_UNPIVOTED`, `report::shown_notes`). §8.2 was ruled a note.
- **A binding is reported as what the file has**: `jahr<-the header of 3
  columns` (unquoted: it is no header cell), not the unpivot's own output name.
  In `--json` the binding carries `unpivot: "header" | "cells"`.
- **The review of the first cut found four wrong readings** (2026-12-05), each
  now a test in `tests/wide.rs`. (1) The header retry accepted any plan that
  passed, and a row of data satisfies the wide pair by itself: a headerless
  long file under a target whose other columns are `if_missing = 'null'` was
  served with its first row as the keys. The headed reading now stands only if
  a column outside the wide pair binds by name (`fit::binds_by_name`). (2) A
  date key ambiguous alone (`01/02/2021`) was left out; a cell whose only
  failure alone is an ambiguity is now a candidate, and the keys typed together
  settle or refuse it (`fit::key_candidate`). (3) An edit to `keys` did not
  reach a member already planned: conformance now refuses an unpivot of a
  column the declaration does not make a key (`Mismatch::Wide`), and `fit_pile`
  re-plans tdy's own unpivot sidecars every fit, since only a plan sees that
  the file has a key the old sidecar lacks. (4) A listed key matched by
  `bind`'s ladder, so `q1` joined `Q1` as a third key; a listed key is a value
  and is matched as written. Also: the undeclared hint goes on one column, the
  first whose type is not a measure's; a key hashes with its own separator.
- **`Gap` has two additions, not three**: `Gap::Wide` (too few key columns,
  duplicate keys) and a boxed `wide` hint on `NoCandidate`. A value cell that
  does not type is the existing `Untypable`, naming the header it is under.
- **Not built in step 1:** the workbench remedy that writes the two `OPTIONS`
  into the target (`tdy-tui/src/remedy.rs`); the draft's NOTE fires for a file
  sniffed whole, not for one block of a split file.
