# 2019-05-14 nobel — log

Script `nobel_winners.R`:
- `archive.csv` -> `nobel_winners.csv` (clean names; `year` -> `prize_year`, `sex` -> `gender`).
- `Chemistry|Medicine|Physics publication record.csv` -> `nobel_winner_all_pubs.csv` (stacked, plus
  `category` = chemistry/medicine/physics from which file).
- `Prize-winning paper record.csv` is in the folder but feeds neither table (not copied).

## nobel_winners.csv

Attempt 1. `winners.tdy.sql` from `tdy draft raw/archive.csv`, renamed columns, and `birth_date DATE`
(the draft had said TEXT; `tdy profile --column 'Birth Date'` showed one shape, `9999-99-99`, for all
940 non-empty values, so DATE was tried). `tdy fit` (`fit_winners_1.txt`):

    raw/archive.csv          GAP
        `birth_date` (DATE): reads "Birth Date", whose values cannot produce that type
            row 1: cannot parse "1852-08-30": date does not match format "%Y%m%d": input contains invalid characters

The refusal is right, the message is not: row 1 is a valid date and `%Y%m%d` is not the format in the
file. The values that are not dates are `1898-00-00` (row 343, Albert John Lutuli) and `1943-00-00`
(row 749, A. Michael Spence), found with a Python pass. `--propose` added nothing.

Attempt 2. `birth_date TEXT` in the target; `TRY_CAST(birth_date AS DATE)` in `nobel_winners.sql`, which
is what the published table holds (readr typed the column as date and turned those two into NA).
`tdy fit` -> `1 of 1 file(s) fit`, no review (`fit_winners_2.txt`). `death_date` is a declared DATE.
`compare_nobel_winners.py` (key prize_year, category, laureate_id, organization_name, organization_city):
header equal, 969 = 969 rows, key sets equal, 17442 cells: 15404 exact, 2038 both missing, 0 different.

Outcome: IDENTICAL. Note the published table lost information the raw has (two partial birth dates ->
NA); the SQL reproduces that loss on purpose. Without the TRY_CAST the result would differ in exactly
those 2 cells, tdy carrying the raw text.

## nobel_winner_all_pubs.csv

Attempt 1 (the delivered one). `pubs.tdy.sql`: ten columns by `matches`, `is_prize_winning_paper TEXT`
(published keeps YES/NO; the draft proposed BOOLEAN), `provenance = 'true'`, `plans = 'lock'`.
`tdy fit` -> `3 of 3 file(s) fit`, `3 member(s) share 1 plan(s)`, no review, no notes (`fit_pubs_1.txt`).
`nobel_winner_all_pubs.sql`: projection + `category` from `_member` (CASE on the file name).
`compare_nobel_winner_all_pubs.py` (key category, laureate_id, paper_id, title; 4 duplicated keys on both
sides, paired by ordinal; files read with surrogateescape because the published CSV is not valid UTF-8):
header equal, 93394 = 93394 rows, key sets equal, 1027334 cells: 1008296 exact, 18979 both missing,
59 different.

The 59: 4 `journal` cells (Medicine) and 55 `affiliation` cells (Physics, all laureate 10022). The raw
bytes there are not UTF-8 (mojibake in the source). The published table carries the bytes unchanged; tdy
decoded Medicine as Shift_JIS and Physics as GBK without saying so, producing CJK characters and
swallowing an ASCII `_`. See `SILENT_WRONG.md`. Classified `tdy_wrong` (with the caveat there: no
decoding recovers real text; the complaint is the unrecorded guess and the altered ASCII).

Attempt 2 (side experiment in `repro/`, not applied to the delivered table). A hand-written sidecar with
`encoding = "windows-1252"`, `method = "manual"`, `tdy validate --stamp`: fit says
`fits (hand-written spec)`, no review, and the value comes back one character per byte. So the encoding
can be pinned, but only in a sidecar, per member; a target cannot say it. Even so the output could not be
string-identical to a published file that is not valid UTF-8, so the table stays PARTIAL.

Outcome: PARTIAL — all rows and 1,027,275 of 1,027,334 cells reproduced; 59 cells differ.
