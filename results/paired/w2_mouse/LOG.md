# w2_mouse — rafalab_ds4stats: data/mouse-raw-data.xlsx -> rdas/mouse.rda

tdy 0.5.0 (`target/release/tdy`, not rebuilt), backend none. Second wave; rulings of PROTOCOL.md apply.

## Pairs in the repository

Searched `*.R`, `*.Rmd`, `*.qmd` for `read_excel|read_csv|read.csv|save(|saveRDS`. `data/` holds one
file (`mouse-raw-data.xlsx`), `rdas/` one (`mouse.rda`). That is the only pair. The other
`read_csv`/`read.csv` calls (lectures/01, 02-A, 03; solutions-lab-03 line 33) read files from the
`dslabs` package or a URL, not from `data/`, and nothing is saved from them. No further pair to work
or to list.

No code in the repository *writes* `mouse.rda` (no `save(` anywhere). The code relating the two is
`solutions/solutions-lab-03.Rmd` lines 96-221 (same as `labs/lab-03.Rmd`): it rebuilds the table
from the workbook (`new_dat`) and compares it to the loaded `dat` after recoding `DNA` 1..4 to
`141G6, 152F7, 230E8, 285E6` (`setdiff(new_dat, dat)`). Meaning taken from it: Sheet2 is four
tables side by side (one per DNA fragment, headers `<fragment>.<var>`), stacked with rows holding NA
dropped; Sheet1 is blood pressure keyed by three id parts, id = `#a-b-c`; inner join on `line`.
Column meanings from `labs/lab-01.Rmd` (DNA 1=141G6; 2=152F7; 3=230E8; 4=285E6).

## Published table: .rda exported to CSV

Command (base R, `/usr/bin/Rscript`, script `export_rda.R` in this folder):

    Rscript --vanilla export_rda.R /home/umatter/tools/tdy/corpus/03_course_labs/rafalab_ds4stats/source/rdas/mouse.rda published

It `load()`s the file and writes each data frame with `write.csv(row.names = FALSE, na = "NA")`.
One object: `dat`, class `spec_tbl_df/tbl_df/tbl/data.frame`, 537 x 8 -> `published/dat.csv`.
Column classes: DNA numeric, line character, tg numeric, sex numeric, age numeric, weight numeric,
bp numeric, cage numeric. No factors, no dates, no NA.

## Raw file

`raw/mouse-raw-data.xlsx`. Sheet1 A1:D548: `line.1, line.2, line.3, bp`, 547 rows. Sheet2 A1:X178:
24 columns, four blocks of six (`141G6.line … 285E6.cage`), 177/158/37/160 filled rows, the shorter
blocks blank below their end (no partial rows).

## Attempt 1

Five targets, all `plans = 'lock'`: `bp.tdy.sql` (`sheet = 'Sheet1'`, `line_1..3 BIGINT NOT NULL`
with `matches = 'line.1'` etc., `bp DOUBLE`) and `w_<fragment>.tdy.sql` x4 (`sheet = 'Sheet2'`,
six columns each bound by `matches = '<fragment>.line'` …). `tdy fit <target>` each.

- the four `w_*`: `fits`, no note, no review. Lock written.
- `bp`:

      raw/mouse-raw-data.xlsx  GAP
          `line_3` (BIGINT): reads "line.3", whose values cannot produce that type
              row 246: cannot parse "73A": invalid digit found in string
      Error: 1 file(s) cannot reach the declared schema; no lock written. Fix them, exclude them, or widen the target.

  Correct: Sheet1 row 246 holds `73A` (one cell). My declaration was wrong, not tdy.

## Attempt 2

`line_3 TEXT NOT NULL`. `bp` fits, no note, no review. Query `dat.sql` (11 lines): the four weight
targets stacked with a literal DNA code 1..4, rows with a NULL in any of the six columns filtered
(the script's `drop_na`; here those are only the blank rows under the shorter blocks), inner join to
`bp` on `'#' || line_1 || '-' || line_2 || '-' || line_3`. All ordinary SQL; no `col_N`, no `_row`,
no sidecar. Output `dat.out.csv`, 532 rows.

    python3 -P compare_dat.py published/dat.csv dat.out.csv
    header equal (names and order): True
    rows published 537 rows tdy 532
    cells compared 4296 {'exact': 4151, 'exact_num': 105, 'different': 40}
    published rows with no partner 5 tdy rows left over 0

`exact_num` = same number written differently (published `122`, tdy `122.0` for DOUBLE columns);
recorded as `cells_close`.

The five published rows with no partner:

    1,#85-12-1,0,0,101,999,999,1   (… -2, -3, -4, -5 likewise)

Referee: the raw workbook. Checked with openpyxl over every cell of both sheets: no id `#85-12-*`
in Sheet2, no row `85,12,*` in Sheet1, and the value 999 occurs nowhere. These five rows (weight
999, bp 999) are not in the raw file; they are in the published object only (lab-02 uses them as
planted outliers: "a 1,000 gram mice does not exist"). The repository's own reconstruction
(`new_dat`) cannot produce them either. Kind `published_wrong` (rows absent from the source),
5 rows = 40 cells. Not reproduced, by rule.

Independent checks of tdy against an openpyxl pass over the raw file: rows per block 177/158/37/160
(= tdy `count(line)`), weight sums 5074.4 / 4778.2 / 1091.1 / 4457.8 (tdy equal to float
summation order), Sheet1 547 rows, bp sum 68321.372 (same), 547 distinct ids, 532 of them in
Sheet2 (the 15 `#44-22-*` ids have a blood pressure and no weight row) -> 532 joined rows.

## Acceptances

None asked, none given.

## Observations on tdy

- Tables side by side in one sheet were read by declaration alone here, one target per block,
  because each block's header cells carry their own prefix (`152F7.weight`); `matches` with a dot
  in the spelling works.
- Each `w_*` dataset returns 177 rows: a block shorter than the sheet yields all-NULL rows below
  its end (19, 140 and 17 of them), with no note. The cells are empty in the file, so no value is
  wrong, but `count(*)` over `w_230E8` is 177 for 37 mice; a user must filter. A declared key
  column `NOT NULL` would presumably refuse instead of dropping (not tried).
- No silent wrong value found.

## Not verified

- Whether readxl's own reading of `line.3` (text, because of `73A`) renders integers exactly as
  tdy's TEXT column does was not run in R (readxl not used); the join matched all 532 ids, which
  shows tdy rendered them `1`, not `1.0`.
- `NOT NULL` on the weight tables' `line` was not tried.
