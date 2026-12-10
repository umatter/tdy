# 2020-03-31, tables other than beer_states — log

tdy 0.5.0 (`target/release/tdy`), backend none. Raw copies: `raw/size/` (ttb_brewery_size_2009..2019.xlsx,
the eleven years the script reads; the 2008 workbook is downloaded but never read by the script and was not
copied) and `raw/monthly/` (the 24 ttb_monthly_stats_2018-*/2019-*.xlsx).

## Which table comes from which raw files (from scrape_beers.R)

| published table | source | in scope |
|---|---|---|
| brewer_size.csv (137 rows) | `ttb_brewery_size_{2009..2019}.xlsx` (`get_beer_brewers`, `2009:2019`) | yes |
| beer_taxed.csv (1580 rows) | 2008, 2009, 2011-2017: monthly PDFs (`get_beer_tables`); 2010: derived from the 2009 and 2011 PDFs' prior-year columns; 2018-2019: `ttb_monthly_stats_{year}-{month}.xlsx` (`get_excel_tables`) | the 260 rows of 2018-2019 only |
| brewing_materials.csv (1440 rows) | monthly PDFs only, 2008-2017 (2010 derived); the script says "no data for 2018/2019" | no: OUT_OF_SCOPE |
| brewing_products.csv (1440 rows) | written by no script in the folder; byte-identical to brewing_materials.csv (`cmp`) | no: OUT_OF_SCOPE |

## brewer_size.csv

**Attempt 1** — `size.tdy.sql` with all four measures DOUBLE. Output: `attempt_size_1.txt`. 10 of 11 fit (each with
a review); 2009 refused:

    raw/size/ttb_brewery_size_2009.xlsx GAP
        `total_shipped` (DOUBLE): reads "Total Shipped (Exported) (6)", whose values cannot produce that type
            row 9: cannot parse "Sum: 12,365.55": invalid float literal

Correct refusal: cells E18:E20 of the 2009 sheet are the strings `Sum: 12,365.55`, `Sum: 123.68`, `Sum: 119.27`.
No target option strips a prefix (`strip` exists only in a sidecar), so the choice was a manual sidecar for 2009 or
declaring the column TEXT. Chose TEXT.

**Attempt 2** — `total_shipped TEXT`. Output: `attempt_size_2.txt`. 11 of 11 fit, lock written, all 11 members REVIEW:

    REVIEW: a run of 6 line(s) at lines 1–6 was not read; a run of 12 line(s) at lines 24–35 was not read — accept only if those lines are not part of this dataset

Checked every run in every workbook with `inspect_dropped_size.py` (openpyxl): lines 1–6 are the letterhead
(DEPARTMENT OF THE TREASURY … report date), the lower run is `Legend` plus eleven footnote lines; no row in any
of them has more than one filled cell. Judgement right, so accepted all 11
(`tdy fit size.tdy.sql --accept raw/size/ttb_brewery_size_<year>.xlsx`, eleven times).

Then found by reading the output that **the `Total` row of every sheet is not in the dataset**. The plan in the lock
has `skip_rows head = 1, tail = 1` and the note `"dropped a trailing summary row"`; that note is in
`size.tdy.lock` (11 times) and is printed nowhere in the `tdy fit` report (0 occurrences in `attempt_size_*.txt`),
and it is not among the review reasons. The published table keeps the Total rows, so `brewer_size.sql` recomputes
them (sum per year), as the worked example did.

`brewer_size.sql` (14 lines): year from `_member` (`provenance = 'true'`); the script's recodes (`0 Barrels`/`Zero
barrels` → `Under 1 Barrel`, strip ` (5)`, trim); the script's filter on `taxable_removals`; `total_shipped` = first
run of digits of the text cell, which is the script's `str_extract(total_shipped, "[:digit:]+")`; Total rows
recomputed, their `total_shipped` as `floor(sum(numeric cells))`.

Compare (`python3 -P compare_brewer_size.py <published> brewer_size.out.csv`, output in `compare_brewer_size.txt`):

    header equal (names and order): True
    rows published 137 rows tdy 137 | keys only in published 0 | only in tdy 0
    cells compared 548 | exact 543 | within 1e-9 2 | both missing 3 | different 0

Key is (year, brewer_size, occurrence): 2019 has `Under 1 Barrel` twice after the script's recode.

Caveats that the zero hides:
- The 11 Total rows (44 cells) are **computed in SQL, not read** from the sheet's Total line. They agree with the
  published values (2 of them only to 1e-9).
- Published `total_shipped` is not the raw value anywhere: the script keeps the first digit run, so `3639970.11`
  is published as `3639970` and, for 2009, `Sum: 12,365.55` as `12`, `Sum: 123.68` as `123`, `Sum: 119.27` as `119`.
  The SQL reproduces that rule on purpose; the raw file contradicts the published 12 (it says 12,365.55).

## beer_taxed.csv (2018-2019 part only)

**Attempt 1** — `monthly.tdy.sql`: `type` from `col_4`, four DOUBLE measures matched on the header cells' words
(`Current Month`, … — the cells hold line breaks; normalised matching bound them), `na_values = '.'` on the two
cumulative columns (2018-01 writes `.` there). Output: `attempt_taxed_1.txt`. 24 of 24 fit, no review, 5 distinct
plans. The label column D has no header cell (A8:D8 is one merged cell holding "1 Barrel is equivalent to 31
gallons."), so it can only be named `col_4`, tdy's positional name. The TOTAL Removals row has an empty D cell; its
label is in column C.

**Attempt 2** — added `removal_group TEXT OPTIONS(matches = 'col_3')` to carry column C. Output:
`attempt_taxed_2.txt`. 24 of 24 fit, no review. `beer_taxed.sql`: year and month from `_member`; label recode
through a VALUES table (the script assigns its labels by row position; the SQL recodes the file's own labels to the
same vocabulary); constants. Compare: 261 tdy rows against 260 published, one key only in tdy:
`(2019, 7, For vessels and aircraft)`. Raw 2019-07 row 16 has that label with E and F empty and G = 352, H = 694.
The script's `filter(!is.na(x5))` drops it; tdy read it with two NULLs. tdy is right about the file; the drop is the
script's rule.

**Attempt 3** — added `WHERE month_current IS NOT NULL` to the SQL (the script's filter, expressible). Compare
(`python3 -P compare_beer_taxed.py <published> beer_taxed.out.csv`, output in `compare_beer_taxed.txt`; published
side restricted to year >= 2018):

    header equal (names and order): True
    rows published 260 rows tdy 260 | keys only in published 0 | only in tdy 0
    cells compared 1820 | exact 1772 | within 1e-9 0 | both missing 48 | different 0

Outcome PARTIAL: 260 of the 1580 published rows. The other 1320 (2008-2017) come from PDFs and were not attempted.

## brewing_materials.csv, brewing_products.csv

OUT_OF_SCOPE. Source is `pdftools::pdf_text` over the monthly PDFs of 2008, 2009, 2011-2017 (2010 derived from
them); no xlsx contributes a row (years present in the published file: 2008-2017, 144 rows each). Nothing was run.
brewing_products.csv is byte-identical to brewing_materials.csv and no script in the folder writes it.

## tdy behaviour worth noting

1. `dropped a trailing summary row` is recorded in the lock's plan notes but not shown in the `tdy fit` pile report
   and is not a review reason, while the letterhead and legend (one cell per row) are a review on every member.
   The row dropped is the sheet's `Total` line. Not a wrong value; a dropped row one finds only by reading the lock
   or the output.
2. The reviews fired for runs in which every row has exactly one filled cell (letterhead rows are merged A:E).
   The README says one cell per row over a wider table asks nothing.
3. No target option names a column that has no header cell other than tdy's own `col_N`, and none fills a merged
   label column down; `matches = 'col_4'` worked.
4. A year or month that is only in the file name has no target option; `provenance = 'true'` plus a regex on
   `_member` in SQL was the route that avoided a hand-written `source_name` sidecar.
5. A column with a few prefixed numbers (`Sum: 12,365.55`) has no declarable reading (`strip` is sidecar-only); TEXT.

Not finished / not done: nothing was attempted for the PDF-sourced rows; the sheets' own Total lines were not
compared cell-for-cell with the raw (only the SQL sums against the published values); the 2008 size workbook was
not read.
