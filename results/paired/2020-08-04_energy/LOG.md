# 2020-08-04 energy — log

Binary: `/home/umatter/tools/tdy/target/release/tdy` 0.5.0, backend none. Raw:
`Electricity_generation_statistics_2019.xlsx` (copied to `raw/`). Published tables:
`energy_types.csv` (296 rows), `country_totals.csv` (185 rows), both made from sheet 3
(`Table 1; Table A-M`). `country_capacity.csv`: neither it nor its raw
`national_generation_capacity_stacked.csv` is in the week folder or anywhere in `corpus/`
(`find corpus -name 'national_generation_capacity*'`: nothing) -> OUT_OF_SCOPE.

## The raw layout

Sheet `Table 1; Table A-M` holds thirteen tables (A..M) stacked 34 rows apart. Each is 16 rows
by up to three countries side by side: row 1 = country code in a merged cell over five columns
(`BE`, `BG`, `CZ`), row 2 = `2016 | 2017 | 2018 | 2017/2016 | 2018/2017` repeated per country,
then 14 statistic lines whose labels are in column C (no header cell over them). Table M holds
one country (GE). 37 countries in all. Under each table sits a second, percentage table that the
published files do not use. Both published tables are the same data, split by statistic line.

## Attempts (shared by both tables: one target feeds both queries)

1. `a1.tdy.sql` — the natural declaration: `type TEXT`, `year BIGINT from = 'header'`,
   `gwh DOUBLE from = 'cells'`, `sheet = 'Table 1; Table A-M'`. `tdy fit a1.tdy.sql --dry-run`:
   GAP on all three columns, e.g.
   ```
   `type` (TEXT): no column of this file binds
       looked for "type"
       the file has ["col_1", "col_2", "col_3", "col_4", "col_5", "col_6", "col_7", "col_8", "col_9", "col_10", "col_11", "col_12", … 6 more]
   ```
   The sheet is framed headerless (`tdy sniff`: "no header row detected; columns are named
   col_1, col_2, ...", confidence 0.50). No wide-layout hint is offered. The header search has
   nothing to hold on to: the label column has no header cell, so no row "spells a declared
   column outside the wide pair".
2. `a2.tdy.sql` — same with `type ... OPTIONS(matches = 'col_3')` and `na_values = ':'`.
   `type` now binds positionally; `year` and `gwh` still "no column of this file binds".
   Even had a header been found, the declared wide reading could not read this: a year occurs
   three times in one header row (README: "No key twice ... refused"), the country is a second
   header row (README: "A header in two rows ... still a sidecar written by hand"), and nothing
   in a target can name a cell range. So the declaration stops at: sheet, column names/types,
   the missing-value token. Everything about *where* the tables are is by hand.
3. Hand-written sidecars with `range` (final). A sidecar belongs to a file and holds one
   `range`, so thirteen tables need thirteen copies of the workbook: `raw/table_A/ … table_M/`,
   each with `<workbook>.tdy.toml`, `method = "manual"`, written by `gen_sidecars.py` and
   fingerprinted with `tdy validate <copy> --stamp`. Per table, by hand: the A1 range
   (`C46:R61`, +34 rows per table, `C454:H469` for M) and the three country codes (to spell the
   promoted header names). Each sidecar: `range` -> `promote_header rows = 2` (merged country
   code fills right, joined: `BE 2016`, `BE 2017/2016`, …; the label column becomes `col_1`) ->
   `unpivot` of the nine `<CC> <year>` columns (ratio columns left out) -> `split_column` on
   " " into `country`, `year` -> four typed columns, `gwh` with `na_values = ["", ":"]`.
   - First try of the target used `files = 'raw/table_*/*.xlsx'`:
     `Error: no files matched ["raw/table_*/*.xlsx"] beside electricity.tdy.sql` — a wildcard
     in a directory component does not match. Listed the thirteen directories instead.
   - `tdy fit electricity.tdy.sql`: 13 of 13 fit, each `REVIEW (hand-written spec)`:
     ```
     REVIEW: `gwh` is read from the cells under 9 column(s) unpivoted into `country_year` — no column of the file is named `gwh`, so what those cells are is asserted by whoever wrote the spec
     ```
     (3 columns for table M). Full output: `fit_before_accept.txt`.
   - Accepted all 13 (`--accept raw/table_X/Electricity_generation_statistics_2019.xlsx`):
     the judgement is right — the table's title rows say "Electricity Statistics, 2016-2018
     (GWh)" and the nine columns are the 2016/2017/2018 columns of the three countries.
     Output: `fit_after_accept.txt`. `tdy check electricity.tdy.sql`: "`electricity` is ready
     to query."
   - Queries `energy_types.sql`, `country_totals.sql` (31 lines each, identical but for
     `NOT IN` / `IN`): strip the list numbering and "of which: " from the label, drop the
     value-less "of which :" line, pivot the three years back to columns (the published tables
     are wide by year), `level` by CASE, `country_name` by a VALUES lookup.
     `tdy query "$(cat x.sql)"` failed because the file starts with a `--` comment
     (`error: unexpected argument '-- country_name is not in …' found`); `tdy query -o out -- "$(cat x.sql)"` works.
   - Compare (`compare_<table>.py`, output in `compare_<table>.txt`):
     - energy_types: 296 vs 296 rows, key sets equal, 1480 cells: 1472 exact, 0 close,
       8 both missing, 0 different.
     - country_totals: 185 vs 185 rows, key sets equal, 925 cells: 919 exact, 0 close,
       6 both missing, 0 different.
     Missing cells: `country_name` for UK (8 + 5 rows) and MT Exports 2016 (raw cell N229 is
     ":" = "Not available", read as NULL through `na_values`).

## Where the work happened

- Declaration (`electricity.tdy.sql`): column names, types, sheet, `na_values = ':'`, the
  member list.
- Hand-written sidecars (13, generated): cell range, two-row header, unpivot, split of the
  header into country and year. `manual_sidecar: true`.
- SQL: label recode, row filter, pivot of year back to columns (an aggregate), level, name
  lookup. No structural rebuilding from text; `sql_did_structural_work: false`. The pivot is
  the inverse of the sidecar's unpivot: with a `range` per *country* the years could have stayed
  columns, but the label column (C) is not adjacent to the second and third country's cells, so
  a per-country range cannot carry the labels.
- `country_name` is **not in the raw file**. The script took it from the R package
  `countrycode`; the SQL restates that lookup as a 36-row VALUES list written from ISO names
  (UK has none: iso2c is GB). `EL -> Greece` follows the published table; the script as
  committed would give NA for EL (iso2c GR), so the published file was evidently made with a
  different lookup than the one in `energy.R`. This is outside what tdy reads.

## tdy observations

- Every member's fit report carries twelve notes of the form
  `note: the split found a block at lines 45–60 whose header reads like data (a number over a numeric column); this file is read whole`
  although the member's hand-written sidecar reads a declared `range`, not the whole sheet.
  The values confirm the range is what is read; the wording "this file is read whole" is wrong
  for these members. (The block is Table A, sheet rows 46–61 as openpyxl and Excel count them, sheet dimension
  A1:R483; the note says "lines 45–60", one less. Cause not investigated.)
- Text cells arrive trimmed (`'   Hydro '` -> `Hydro`); matched what the script did, noted only
  because it is not something the sidecar asked for.
- `tdy sniff FILE` writes a sidecar beside the file (removed before fitting).
- No silent wrong value found: every numeric cell of both published tables equals tdy's
  exactly.
