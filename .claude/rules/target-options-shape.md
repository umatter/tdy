---
paths:
  - "src/{target,conform,fit}.rs"
  - "tests/{wide,section_labels,header_rows,ranges}.rs"
---

# Target options that say where the table is and what shape it has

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
  under a declared wide reading and a by-name target `fit_framed` looks for the header row itself
  (**The header search**, below) and keeps a frame only if the whole plan passes.
  `fit_with_frame` is the one-frame function everything used to call `fit_framed`.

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
`.....` as a missing value, until `na_values` (`target-options-values.md`).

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

`Gap` is at clippy's `result_large_err` limit (128 bytes): the hint is a `Box`, and `long_form`
became `Box<str>` to pay for it. A new field there needs the same treatment. `tdy draft` notes a
wide file (`sniff::WIDE_LAYOUT`) and the declaration that reads it long, and never writes it. The
pile is `testdata/wide_exports/` (`21_wide_exports.py`): four members fit (one already long), four
are refused, and `tests/wide.rs` asserts 835.75 over 19 rows — a planner that also unpivoted
`Total` would report 865.75. Not built: transposed frames and pivot (the page's steps 2 and 3),
and a workbench remedy that writes the declaration.

The fixture piles and real-workbook checks behind section labels, `header_rows` and `ranges`, with
what each leaves unbuilt, are in `docs/design/2026-12-17-declared-target-options.md`.
