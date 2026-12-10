# 2019-11-05 commute — log

Binary: /home/umatter/tools/tdy/target/release/tdy 0.5.0, backend none. Raw copies in `raw/`.

## Which cleaned table comes from which raw files (bike_walk.R)

- `commute.csv` <- `supplemental-table1..6.xlsx` (1-3 bicycle, 4-6 walking; 1/4 small, 2/5 medium,
  3/6 large cities), row-bound, rows with missing `n` and rows naming a "government"/"goverment"
  dropped, `city` split at ", " into city/state, left-joined to R's built-in
  `state.name`/`state.abb`/`state.region`.
- `table_3.csv` is read by the script and sliced into six in-memory tibbles (age, gender, race, ...);
  none is written to disk. It is the only other CSV in the folder and it is a raw input, so there is
  no second published table. Not worked.

Each workbook: one sheet, five one-cell title rows, header in row 6 (`City`, `Number of workers who
commuted by bicycle` / `... who walked to work`, `Percentage of workers`, `Margin of \nerror (±)2 `),
data, then four one-cell rows (`FOOTNOTES:`, two notes, `Source:`) directly under the table, no blank
row. In table1 the percent/moe cells of some rows are stored as text (`'0.0'`).
(openpyxl is not installed here; raw cells were inspected with a stdlib zip/XML reader.)

## Attempt 1 — one target over six files, `n BIGINT` nullable

`tdy fit commute.tdy.sql --dry-run`: 6 of 6 fit; title block and header found with nothing declared.
On every member:

    note: one-cell rows at the end are read as data: the last 4 row(s) hold one cell each (the first: "FOOTNOTES:") and each is a record with NULL beside it — if they are footnotes, cut them with skip_rows (tail = 4) in the member's sidecar

and on table1:

    REVIEW: `n`: this member's typical value (median 54) is 12.14× the pile's (median 655.5) — a different unit? Accept only if these really are the same unit as the other members'

The footnotes would have been four rows per file with city = the footnote text and NULL numbers.
The note said so; nothing silent. Rather than a sidecar (or filtering in SQL as the R script does
with `!is.na(n)`), changed the declaration.

## Attempt 2 — `n BIGINT NOT NULL`

A count of workers is never missing in the table, so declared it. Dry run: 6 of 6 fit, each with

    note: notes under the table: the last 4 row(s) hold one cell each, and the first of them ("FOOTNOTES:") cannot be read as the column it sits in — they are not read

Same magnitude REVIEW on table1. Judgement: all six tables count workers (persons); small cities
are simply smaller. Accepted:

    tdy fit commute.tdy.sql --accept raw/supplemental-table1.xlsx
    -> 6 of 6 file(s) fit `commute`. plans: 6 member(s) share 6 plan(s), held in the lock

Row counts 1463/178/111/1463/178/111 and per-file sums of n, percent, moe equal an independent
stdlib pass over the xlsx XML (n: 191477, 95968, 284377, 796415, 323651, 1292705).

`commute.sql` (21 lines): city_size and mode recoded from `_member` (`provenance = 'true'`), the two
"government" filters, `split_part` for city/state, a 50-row VALUES list standing in for R's built-in
state table (not on disk anywhere; written from knowledge, verified only by the comparison), left join.

    tdy query "$(cat commute.sql)" -o commute.out.csv
    python3 -P -I compare_commute.py <published commute.csv> commute.out.csv

    columns equal (names and order): True
    published rows 3496 tdy rows 3496 keys only in published 0 only in tdy 0
    non-key cells compared 17480 exact 17472 close(1e-9) 0 both missing 8 different 0
    key cells (string-exact by key match) 13984 -> total cells 31464 total exact 31456

The 8 both-missing cells are state_abb/state_region of the four rows whose state is not one of the
fifty (2 x District of Columbia; `Ca` and `Massachusett`, truncated in the raw file itself).
Raw floats such as 1.1000000000000001 are the double 1.1 on both sides.

Outcome: IDENTICAL, 2 attempts, 1 acceptance, no sidecar, no structural SQL.

## Observations

- The wording of the cut note ("FOOTNOTES:" "cannot be read as the column it sits in") is off for
  this case: the cell sits under `city TEXT` and reads fine; what failed is the NOT NULL `n` beside it.
- Attempt 1's remedy names only a hand-written sidecar (`skip_rows (tail = 4)`); it does not mention
  that declaring a numeric column NOT NULL makes tdy cut the notes itself.
- city_size/mode are facts carried only by the file name/title; no declaration option produces them
  (`source_name` is sidecar-only), so SQL recodes `_member`.
- `tdy query` takes SQL text only, no file argument; used `"$(cat commute.sql)"`.
