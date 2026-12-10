# 2021-02-09 (TidyTuesday "wealth and income") — log

tdy 0.5.0, backend none. Raw files copied from
`corpus/90_supplemental/tidytuesday/source/data/2021/2021-02-09/` into `raw_*` subfolders; the
published CSVs were read in place, never copied. `sh run_all.sh` re-runs every query with
`--frozen` and every comparison; its last output is `compare_output.txt`.

## Which table comes from which raw file (from cleaning_script.R)

| published table | raw file(s) | target(s) |
|---|---|---|
| income_limits.csv | h01ar, h01a, h01b, h01h, h01w, h01wnh .xlsx | h01 |
| income_aggregate.csv | h02ar, h02a, h02b, h02h, h02w, h02wnh .xlsx | h02 |
| income_mean.csv | h03ar, h03a, h03b, h03h, h03w, h03wnh .xlsx | h03 |
| income_distribution.csv | h17.xlsx | h17 |
| student_debt.csv | StudentLoans.xlsx | student_debt_val, student_debt_pct |
| retirement.csv | Retirement.xlsx | retirement |
| home_owner.csv | Homeownership.xlsx | home_owner |
| lifetime_earn.csv | LifetimeEarnings.xlsx | lifetime_earn |
| lifetime_wealth.csv | WealthbyRaceoverLifetime.xlsx | lifetime_wealth |
| race_wealth.csv | WealthbyRace.xlsx | race_wealth |
| income_time.csv | IncomeDistribution.xlsx | income_time |

Those are all eleven CSVs in the week folder. Raw files with no published table (not a case):
h06*.xlsx, h08.xlsx, AssetSubsidies.xlsx, WealthDistribution.xlsx (the script writes
`wealth_distribution.csv`, which is not in the folder), `~$h06ar.xlsx` (an Office lock stub).

## The census workbooks (H-1, H-2, H-3, H-17): what they look like

One sheet each. Three title lines; then, with **no blank row anywhere**, 1 to 12 stacked
sub-tables, each introduced by one or two one-cell label rows (`Current Dollars` / `2019 Dollars`,
then a race such as `Black Alone (33)`) and a repeated header; two or three footnote lines at
the end. H-1, H-2 and H-17 have a header in two rows (`Year | Number (thousands) | <spanning
title>` over `| | Lowest | Second | …`); H-3 has one header row whose cells hold a line break
(`Lowest⏎fifth`). The label rows are data: the published tables carry `race` and `dollar_type`.
Year cells are numbers or text with a footnote mark (`2017 (40)`, `2013 (38)`).

### income_mean.csv (h03) — 3 attempts, no sidecar

1. Target with `year TEXT matches 'Year'`, `income_quintile TEXT from = 'header', keys = 'Lowest
   fifth, Second fifth, …'` (a space where the cell has a line break), `income_dollars DOUBLE
   from = 'cells'`. All six: GAP — the header row *was* found, the keys were not:
   `0 of the file's unclaimed header cell(s) are among the header cells its `keys` lists, and a
   wide table has at least two: ["Lowest\nfifth", "Second\nfifth", "Middle\nfifth", …]`.
2. The same with a real line break inside each key in the SQL string. The keys match; now
   `` `income_dollars` (DOUBLE): reads "Lowest\nfifth", whose values cannot produce that type
   row 22: cannot parse "Lowest\nfifth": invalid float literal `` — the header repeated above
   the second sub-table.
3. Added the six header cells as `na_values` of the `from = 'cells'` column, so a repeated
   header row reads as `year = 'Year'` with NULL values. **6 of 6 fit, no review, no note
   other than the bindings.** This is a workaround, not what `na_values` is for; the query
   drops `year = 'Year'` by only keeping rows whose `year` starts with four digits.

   What the fit does *not* read, and says nothing about: the lines above the first header.
   The plan is `skip_rows head = 5` (4 in h03ar/h03h), which drops the three title lines **and
   the first sub-table's labels** (`Current Dollars`, `Black Alone or in Combination`). Every
   later label is read as a row (only `year` filled). So `income_mean.sql` has to state what the
   file's first block is: `dollar_type` is `Current Dollars` until a `2019 Dollars` label row
   has been seen, and `race` in the first block of h03a/h03b is the "… or in Combination" group
   by file name. That is the same assumption the R script makes by position; it is not read from
   the file. The footnote lines are read as rows with NULL values and dropped by the same
   `year` filter (no "one-cell rows read as data" note was shown for these members).
   The section labels become columns in SQL with a window over `_row`
   (`provenance = 'true'`): `sql_did_structural_work = true`.

Result: 3708 rows on both sides. Strict comparison: 216 published rows have no partner and 216
tdy rows have none, 107 of the 3492 paired cells differ. Every one of them is the Asian block:
the script labels h03a's 72 kept rows `rep(c("Asian Alone or in Combination", "Asian Alone"),
each = 36)` and `rep(c("Current Dollars", "2019 Dollars"), each = 36)`, but the sheet's order is
AOIC/current (18), Asian Alone/current (18), AOIC/2019 (18), Asian Alone/2019 (18). So the
published file has every (year, AOIC, Current Dollars, quintile) key twice — the second copy is
`Asian Alone (34)` in the workbook (h03a row 27 label; row 29 `2019 | 20636 | …` is published
at line 746 as "Asian Alone or in Combination") — and its "Asian Alone / 2019 Dollars" rows for
the first 18 years are the workbook's AOIC/2019 block. The compare script's diagnostic pass
relabels the published Asian rows by their position and then finds **3708 of 3708 cells exact,
no key missing**. Classified `published_wrong`; outcome IDENTICAL_BUT_FOR_SOURCE.

### income_limits.csv (h01) — 3 attempts, hand-written sidecars

1. Wide target (`keys = 'Lowest, Second, Third, Fourth'`): 0 of 6 fit. Four files frame on a
   data row (`the file has ["2019", "7334", "40200", …]`), two get no header at all (`the file
   has ["col_1", …, "col_7"]`); `year`, `number` unbound. `tdy sniff h01b.xlsx` on its own:
   confidence 0.20, "skipped 7 leading row(s) before the header", first data row promoted.
2. By-name target without a wide reading (`lowest DOUBLE matches 'Lowest, Upper limit of each
   fifth (dollars) Lowest'`, …): 0 of 6, every column "no column of this file binds". The
   two-row header is not found (README: "A header in two rows … still a sidecar written by
   hand").
3. Hand-written sidecars, generated by `gen_sidecars.py` and stamped with `tdy validate
   --stamp`: `skip_rows head 3 tail 2`, two `drop_rows_matching` whose patterns spell the two
   header rows exactly (tab-joined whole row), `unpivot` of `col_3..col_7`, the positional names
   replaced by the header's words with `parse.replace`. No `promote_header`: promoting the
   header would put the first block's two label rows above it, i.e. in the skipped rows.
   Label rows are kept as rows. `tdy fit`: 6 of 6 REVIEW —
   `` `dollars` is read from the cells under 5 column(s) unpivoted into `quintile_col` — no
   column of the file is named `dollars`, so what those cells are is asserted by whoever wrote
   the spec ``. Accepted all six (the cells under those five columns are dollar limits; the
   header rows the patterns drop say so). Race and dollar type are filled from the label rows in
   SQL (window over `_row`); `All Races` and `Hispanic` come from the file name because those
   two workbooks carry the group only in their title line.

Result: 3090 rows on both sides. Strict: 180 rows without partner on each side, 170 of 5820
paired cells differ — again only the Asian block, same script error (h01a row 31 `2019 | 6853 |
40002 …` sits under `Asian Alone (34)`; published line 622 calls it "Asian Alone or in
Combination"). Diagnostic pass: **6180 of 6180 cells exact**. `published_wrong`;
IDENTICAL_BUT_FOR_SOURCE.

### income_aggregate.csv (h02) — 2 attempts, hand-written sidecars

1. Declarative try on h02b (wide target, keys with line breaks, header cells as `na_values`,
   `matches = 'Year, col_1'`): GAP — the sheet is framed with no header (`the file has
   ["col_1", …, "col_8"]`), `number` fails on `row 23: cannot parse "Number (thousands)"`.
2. Sidecars as for H-1 (same generator; six value columns). 6 of 6 REVIEW for the hand-written
   unpivot, all accepted. Race from label rows in SQL.

Result: 1854 rows, same key set, 3708 cells exact, 0 different. IDENTICAL (the script's
`rep(..., each = 18)` is right here because H-2 has no dollar-type split).

### income_distribution.csv (h17) — 3 attempts, hand-written sidecar

1. By-name target using the joined two-row names (`'Median income (dollars) Estimate'`, …):
   GAP; tdy promoted only the *second* header row: `the file has ["col_1", "col_2", "Total",
   "Under $15,000", …]`.
2. Binding that frame instead (`matches = 'col_1'`, `'Estimate'`, keys = bracket names): GAP,
   three reasons, the first two correct refusals:
   `` `income_median`: 2 columns of this file match, which is ambiguous — column 13 named
   "Estimate" and column 15 named "Estimate" `` (median vs mean, told apart only by the first
   header row); the same for `Margin of error (±)`; and
   `0 of the file's unclaimed header cell(s) are among the header cells its `keys` lists … ["Total",
   "Under $15,000", "$15,000 to $24,999", …]` — **a key that contains a comma cannot be
   written in `keys`**. Checked on a three-line CSV: plain, double-quoted and backslash-escaped
   spellings all give that same gap.
3. Hand-written sidecar `raw_h17/h17.xlsx.tdy.toml`: skip 3/3, both header rows dropped by
   exact pattern, columns D..L unpivoted and named, `na_values = ["N"]` on the integer columns
   (5 cells), column C (`Total`) not read. REVIEW for the unpivot, accepted. Race from the 12
   label rows in SQL (here the first label, `ALL RACES`, is below the title lines and is read).

Result: 2916 rows, same key set, 17496 cells: 17451 exact, 45 both missing, 0 different.
IDENTICAL.

## The Urban Institute workbooks — one attempt each, no sidecar

All are small sheets: a title line, a header whose first cell is empty, the table, a blank row,
3–4 source/note lines. A wide declaration read each one; the empty header cell binds as
`matches = 'col_1'`.

- **retirement** — fits with REVIEW `a run of 3 line(s) at lines 14–16 was not read — accept
  only if those lines are not part of this dataset` (source and notes; accepted). 30 rows, 30
  cells exact.
- **home_owner** — same shape, same review for lines 45–47 (accepted). 123/123 exact.
- **student_debt** — two blocks split at the blank row; one target per measure, each excluding
  the other block (`exclude = '…StudentLoans.xlsx#2'`), `plans = 'lock'` since both share the
  file. Each member REVIEW (`table 1 of 2 in this file, split at blank rows …; a run of 3
  line(s) at lines 27–29 was not read …`), accepted: block 1 is the average debt, block 2 the
  share, as their title lines say. SQL joins them. 30 rows, 60 cells exact.
- **race_wealth** — two blocks (average, median) in one target, both members REVIEW (same two
  reasons), accepted; `type` comes from the member name (`…#1` = Average) since the block's
  title line is not read. 96 rows: 72 exact, 24 both missing.
- **lifetime_wealth** — same; years are the header (`year BIGINT from = 'header'`, no keys
  needed). 44/44 exact. 2 acceptances.
- **income_time** — fits with no review; note `notes under the table: the last 3 row(s) hold
  one cell each … they are not read`. 156/156 exact.
- **lifetime_earn** — a sheet with no header: target columns `col_1, col_2, col_3`, fits with
  the note `one-cell rows at the end are read as data: the last 4 row(s) hold one cell each …`.
  SQL keeps rows with a race, names the columns and fills `gender` down (`last_value … IGNORE
  NULLS` over `_row`) — a fill-down done in SQL, flagged. 6/6 exact.

## Acceptances (17)

h01: 6 (hand-written unpivot). h02: 6 (same). h17: 1 (same). retirement 1, home_owner 1
(footer lines not read). student_debt 2, race_wealth 2, lifetime_wealth 2 (block of two +
footer lines not read).

## Housekeeping

- Before reading the protocol's rule closely I ran one `tdy sniff` on a copy of h01b.xlsx in
  the session scratch directory (outside this folder); the copy and its sidecar were deleted.
- Two throw-away tests (`tmpk/`, a comma-in-keys CSV and the h02b declarative try) were made
  inside this folder and removed.
- No silent wrong value from tdy was found; no SILENT_WRONG.md.
