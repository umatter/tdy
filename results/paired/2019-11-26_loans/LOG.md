# 2019-11-26 loans.csv — log

Raw: 13 quarterly workbooks (12 `.xls`, 1 `.xlsx`), copied to `raw/`. Cleaning script: the R block in
the week's `readme.md` / `loans.R` (read_excel skip=4, positional names, drop rows with no `starting`,
drop the repeated header and `Total`, year/quarter from the file name, `na_if(0)`).

Before attempt 1 I ran `tdy sniff` on each file to look at them; it wrote 13 sidecars into `raw/`,
which I deleted before fitting (so every plan below is `fit`'s own).

## Attempt 1 — one target, no sidecars
`loans.tdy.sql`: 8 columns, `matches` for the header spellings (`Starting` / `At Start of Quarter`),
`provenance = 'true'` (for `_member`, the only route from a target to the file name), `plans = 'lock'`.
`tdy fit loans.tdy.sql` → 12 of 13 fit, no reviews; `raw/PCA_Report_FY18Q1.xls` GAP (output in `fit1.txt`):

    `agency_name` (TEXT): no column of this file binds
        looked for "agency_name", "Agency Name"
        the file has ["col_1", "col_2", "col_3", "col_4", "col_5", "col_6", "col_7", "col_8"]
    ... (same for all 8 columns)
    Error: 1 file(s) cannot reach the declared schema; no lock written. Fix them, exclude them, or widen the target.

FY18Q1's sheet is laid out exactly as FY18Q2's (title rows 1–2, blank, band row 4, header row 5, blank
row 6, data from row 7, `Total` row 25); FY18Q2 fits. The one visible difference: FY18Q1's first data
row has an empty `Added` cell (7 filled cells under an 8-cell header). The header in row 5 is
"Agency Name | At Start of Quarter | …" and was not found; the file was framed headerless.

Side tests (not counted as attempts on the table):
- a copy of the target with `sheet = 'Data'` on FY18Q1 alone: same gap.
- `tdy fit loans.tdy.sql raw/PCA_Report_FY18Q2.xls` (single file): refused with the same
  "no column of this file binds … the file has [col_1 … col_8]", although the pile fit says this file
  fits. No note about a split was printed.
- `tdy fit loans.tdy.sql raw/PCA_Report_FY18Q3.xls` (single file) fits, but reads the footnote row 26
  as a record (note: "one-cell rows at the end are read as data …"); the pile fit instead leaves it
  out ("a run of 1 line(s) at lines 26–26 was not read"). I deleted the sidecar this wrote.

## Attempt 2 — hand-written sidecar for FY18Q1
`raw/PCA_Report_FY18Q1.xls.tdy.toml`, `method = "manual"`: sheet `Data`, `skip_rows head = 4`,
`promote_header rows = 1`, the eight columns as float64 (copied from the sidecar tdy wrote for FY18Q3,
stamped with `tdy validate --stamp`). `tdy fit loans.tdy.sql` → 13 of 13 fit, lock written, no review
on any member, nothing to accept (`fit2.txt`). `tdy check loans.tdy.sql` passes.

`loans.sql` (13 lines): year/quarter from `_member` (regexp on `fyNNqN`; `Default_Recoveries_PCA.xls`
is FY15 Q4, as the script says and as the sheet's own title "July 1-September 30, 2015" supports),
`nullif(x, 0)` for the script's `na_if(0)`, `WHERE starting IS NOT NULL AND agency_name <> 'Total'`.

`python3 -P compare_loans.py <published loans.csv> loans.out.csv` (`compare_loans.txt`):

    columns equal (names and order): True
    published rows 291 tdy rows 291 keys only in published 0 only in tdy 0
    cells compared 2037 exact 1857 both missing 180 equal to 1e-9 0 different 0

Key = (agency_name, year, quarter); 7 numeric columns compared.

## Observations
- In 6 members (FY17Q2, FY17Q3, FY17Q4, FY18Q2, FY18Q3, fy18q4) the plan drops the sheet's last row,
  the `Total` line (`skip_rows tail = 1`). The plan's note "dropped a trailing summary row" is in
  `loans.tdy.lock` but is not printed by `tdy fit` for the pile (the report shows only the
  "a run of N line(s) … was not read" notes). No review. Here it is what the published table wants;
  the hand-written FY18Q1 spec keeps its `Total` row and the SQL filter removes it (it is the only
  `Total` row `dataset()` returns).
- The SQL filter `starting IS NOT NULL` removes nothing: `dataset()` returns no such row.
- No silent wrong value found.
