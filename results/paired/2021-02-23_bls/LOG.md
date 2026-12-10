# 2021-02-23 BLS — log

Binary: `/home/umatter/tools/tdy/target/release/tdy` 0.5.0, backend none. Raw copies in `raw/`
(six workbooks) and `raw_htm/` (the HTML file). Nothing written outside this folder except
scratch copies under the session scratchpad.

## employed.csv  (bls-2015.xlsx … bls-2020.xlsx)

Layout of each workbook (one sheet `cpsaat17`, A1:M134): rows 1-3 title block; rows 4-6 a
three-row header (A4 "Industry, sex, and race" merged A4:A6; B4 the year merged B4:M4; row 5
"Total employed" and five major occupation groups, merged across; row 6 eleven minor
occupations); row 7 blank; then six sections (TOTAL, Men, Women, White, Black or African
American, Asian), each a one-cell label row followed by 19 industry rows, sections separated by
a blank row (28, 49, 70, 91, 112); row 133 blank; row 134 a NOTE.

Published table: 8,184 rows = per year 124 sheet rows x 11 occupations. It keeps, as records,
the five later label rows (industry = "Men", …, values NA, race_gender = the section above) and
the five blank spacer rows (industry NA) — artifacts of the script's `slice`/`fill`.

Exploration (scratch copy, not an attempt): `tdy sniff bls-2020.xlsx --no-llm` reads the sheet
positionally (col_1..col_13), confidence 0.50, notes "skipped 8 leading row(s) before the
header" and "the first row is a full row of distinct labels but every column it heads holds the
same kind of value it does, so it was read as data". That frame drops the `TOTAL` label row
(row 8) with the title block and reads the NOTE line (row 134) as a data row; 120 rows.

### Attempt 1 — declared wide reading, no keys
Target: `industry TEXT matches 'Industry, sex, and race'`, `industry_total BIGINT matches
'Total employed'`, `occupation TEXT NOT NULL OPTIONS(from = 'header')`, `employ_n BIGINT
OPTIONS(from = 'cells')`. `tdy fit employed.tdy.sql --dry-run`:

    Error: in employed.tdy.sql: column `occupation`: from = 'header' on a TEXT column needs keys = '…' listing the header cells that are its values (e.g. 'Q1, Q2, Q3, Q4'); any header cell reads as text, so without the list nothing says which columns are keys

### Attempt 2 — same, with `keys = 'Protective service occupations, Production occupations'`
(the only two header cells without a comma). `tdy fit … --dry-run --propose`, every member:

    raw/bls-2015.xlsx        GAP
        `industry` (TEXT): no column of this file binds
            looked for "industry", "Industry", "sex", "and race"
            the file has ["col_1", "col_2", "col_3", "col_4", "col_5", "col_6", "col_7", "col_8", "col_9", "col_10", "col_11", "col_12", … 1 more]

Two things: `matches = 'Industry, sex, and race'` is split at its commas, so the header cell
that names the first column cannot be spelled; and the frame is the sniffer's headerless one,
so no header row is found (the header search needs a row that spells a declared column, and
A4's text is the one it cannot be given). Nine of the eleven key cells contain commas too
("Management, business, and financial operations occupations"), so `keys` could not list them.

### Attempt 3 — quoting the comma
`matches = '"Industry, sex, and race"'` → `looked for "industry", "\"Industry", "sex", "and race\""`;
`matches = 'Industry\, sex\, and race'` → `looked for "industry", "Industry\\", "sex\\", "and race"`.
No escape exists. Besides, README: "A header in two rows (`2024` over `Q1`) … still a sidecar
written by hand" — this header has three.

### Attempt 4 — hand-specified sidecars (last resort; `manual_sidecar: true`)
One spec for all six files, `method = "manual"`: `range = "A4:M132"`, `promote_header rows = 3
join = "|"`, `unpivot` of the eleven occupation columns into `occupation` / `employ_n`. The key
is the joined header `year|major|minor` (upper rows filled right by `promote_header`), so the
year and both occupation levels come from the file's own header cells. Only the header strings
differ per workbook (line breaks, hyphenation), so `gen_sidecars.py` copies them from rows 4-6
with openpyxl; `tdy validate raw/bls-YYYY.xlsx --stamp` accepted all six ("re-fingerprinted …
(method = manual) … ok"), which proves each name is a column of the header tdy promotes.
(Header names were first seen through tdy itself: a probe sidecar naming a column `nope` is
refused with "no column named `nope`; available columns: [...]".)

Target reduced to four plain columns plus `provenance = 'true'` (`_member`, `_row`); `plans =
'lock'` dropped since every member has its own sidecar. `tdy fit employed.tdy.sql`: 6 of 6 fit,
each REVIEW:

    REVIEW: `employ_n` is read from the cells under 11 column(s) unpivoted into `occupation` — no column of the file is named `employ_n`, so what those cells are is asserted by whoever wrote the spec

Accepted all six (`tdy fit employed.tdy.sql --accept raw/bls-YYYY.xlsx`, one per file): the
cells under the eleven occupation headers are the table's employed counts in thousands (title:
"Employed persons by industry, sex, race, and occupation", "[In thousands]"); checked in the raw
sheets. `tdy check employed.tdy.sql`: "`employed` is ready to query."

dataset(): 1,320 rows per member = 120 sheet rows x 11 (6 label rows + 114 industry rows; the
blank rows are dropped by tdy, as documented).

Query (`employed.sql`, 19 lines without comments). What SQL does:
- splits the key into year / major / minor and cleans the header text as the script does
  (newline → space, drop CR, drop "- ");
- **derives `race_gender` from the one-cell label rows** with window functions over `_row`
  (the row above each "Agriculture and related" row, carried down) — tdy has no operator that
  turns section-label rows into a column, so this structural step is in SQL
  (`sql_did_structural_work: true`); the file was not read as text and no header was rebuilt in SQL;
- drops the first label row (the script slices it off), multiplies by 1000;
- **re-creates the five blank spacer rows per year and occupation as all-NULL records** (a
  `UNION ALL` over the label rows), because the published table has them and tdy drops a sheet's
  blank rows. Those 330 records hold no data; without that branch tdy has 7,854 rows, all of
  which are in the published table.

Two SQL slips on the way (not tdy's): `tdy query "$(cat employed.sql)"` fails when the SQL starts
with a `--` comment (clap reads it as a flag: `error: unexpected argument '-- employed.csv …'`;
`tdy query -o out.csv -- "$SQL"` works), and DataFusion wanted the two `NULL` literals aliased
("Projections require unique expression names …").

`python3 -P compare_employed.py <published> employed.out.csv`:

    column names and order equal: True
    rows published 8184 rows tdy 8184 keys only in published 0 keys only in tdy 0
    cells compared 32736 exact 30954 close(1e-9) 0 both missing 1650 different 132

(Key = year, race_gender, industry without CR, minor_occupation. With CR kept in the key the
first run printed "keys only in published 132 keys only in tdy 132" and 0 different cells.)

The 132 differing cells are one string: `industry` of the mining row in 2017 and 2018 (2 years
x 6 sections x 11). Published `Mining, quarrying, and\r\noil and gas extraction`, tdy
`Mining, quarrying, and\noil and gas extraction`. Raw: `xl/sharedStrings.xml` holds the bytes
CR LF inside `<t>` (`<si><t>Mining, quarrying, and\r\noil and gas extraction</t></si>`), not an
escaped `_x000D_`. XML 1.0 §2.11 says a parser passes a literal CR LF on as a single LF, which is
what tdy (calamine) and openpyxl return; readxl keeps the CR. Classified `published_wrong`
(reader artifact), with that caveat: the bytes on disk do contain a CR. The same normalisation
applies to every multi-line header cell, where the script removes CR anyway. tdy says nothing
about it; I do not count it as a silent wrong value because the XML reading is the conformant
one — but it is a place where tdy and readxl disagree on a cell's text.

Independent check (openpyxl): sum of C9:M132 x 1000 per year equals both tables' `employ_n` sums
(2015 569,257,000 … 2020 557,643,000). The published `Manage-ment, business, …` for 2019 is the
raw header's own spelling (no line break after the hyphen), reproduced.

Outcome: IDENTICAL_BUT_FOR_SOURCE.

## earn.csv  (bls-all.htm)

The script reads HTML `<table>` nodes with rvest. Tried once (in `raw_htm/`):

    $ tdy sniff bls-all.htm --no-llm
    warning: heuristics are only 0% confident about bls-all.htm and no LLM backend is configured; using the heuristic spec. Inspect it with `tdy sniff bls-all.htm` or configure a backend.
    Error: resolving output column `col_2`: the spec names `col_2`, but this file's rows yield 1 column(s). Two reads of the file disagreed about its width, which happens when the declared `quote` is not the character the file actually quotes with: a partial read then splits rows differently from a whole one. Check `quote` in the sidecar against the file

The command exited with that error **and left `bls-all.htm.tdy.toml` behind** (delimited, `,`,
five text columns, confidence 0.0, notes "no delimiter or column alignment was found: each line
is being read as a single value", "nearly every column typed as text; the layout may be
misread"). With that sidecar present, `tdy validate bls-all.htm` says `ok` and
`SELECT count(*) FROM messy('bls-all.htm')` returns 16584 — the HTML source lines — with the
note "spec for bls-all.htm has confidence 0.00". tdy has no HTML extraction; the file is not
refused by name. No target, SQL, compare script or out.csv was written for this table.

Outcome: OUT_OF_SCOPE (raw source is on disk but is an HTML page, not a tabular file tdy reads).
