# w2_ecology — Data Carpentry R ecology lesson

Repository: `corpus/90_supplemental/carpentries_r_ecology/source/`. tdy 0.5.0 (the release
binary as built on 2026-12-10). Backend none.

## Provenance: which raw files feed which cleaned table

The script exists: `episodes/data/generating_CSVs.R`. It reads the R package **`ratdat`**
(`surveys`, `species`, `plots`), which is not on disk, and writes four files:

- `cleaned/surveys_complete_77_89.csv` = `left_join(left_join(surveys, species), plots)`,
  `filter(year < 1990)`.
- `raw/surveys_new.csv` = `surveys`, `filter(year >= 1990)`, then deliberately dirtied: five
  sampled rows duplicated, six day-30 dates in April/September moved to day 31, an apostrophe
  pasted onto one `hindfoot_length`, missing `weight` written as 9999, the date pasted into one
  `m/d/yyyy` column.
- `raw/plots_new.csv` = `plots` pivoted wide (one row, columns `Plot 1` … `Plot 24`).
- `raw/species_new.txt` = `species` with genus and species pasted into `species_name`, written
  by `write.table` (space-delimited, every string quoted).

So the "raw" and "cleaned" files are **siblings of one package dataset split at 1990**, not
source and product. Checked on the data: the cleaned table holds record_id 1–16878, years
1977–1989 (16,878 rows); `surveys_new.csv` holds record_id 16879–35549, years 1990–2002
(18,676 rows, 18,671 distinct ids); the two id sets share nothing.

`cleaned/surveys_meanweight_species_plot.csv` has no script file; the lesson text makes it
(`episodes/working-with-data.Rmd`, chunks `sp_by_plot`, `assign-pivot-wider`, `write-csv`):
`read_csv("data/cleaned/surveys_complete_77_89.csv")`, `filter(!is.na(weight))`, mean weight
by `species_id, plot_id`, `pivot_wider(names_prefix = "plot_")`. Its input is the other
cleaned table, not a raw file.

## Verdicts

- **surveys_complete_77_89.csv — OUT_OF_SCOPE.** Its 16,878 survey rows (1977–1989) are in no
  raw file on disk; they come from the `ratdat` package. Only its four lookup columns
  (`genus`, `species`, `taxa`, `plot_type`) could be derived from `species_new.txt` and
  `plots_new.csv`. No attempt counted.
- **surveys_meanweight_species_plot.csv — OUT_OF_SCOPE** under the brief's rule (not derivable
  from the raw files). It is derivable from the other published cleaned table; that run is in
  `supplementary_from_cleaned/` and is **not a study result** (its input is a tidy CSV, so it
  tests SQL aggregation, not tdy's reading of a messy file).

No `<table>.sql`, `compare_<table>.py` or `<table>.out.csv` exists in this folder for either
unit, because neither was worked as a unit.

## What was done besides (none of it counts as a paired result)

### Side check A — tdy's reading of the three raw files (`side_*`)

There is no published cleaned table for 1990–2002, so the referee is an independent Python
pass over the same raw files (`side_check_raw.py`), not a published CSV.

1. `tdy sniff` on each (sidecars it wrote into `raw/` were deleted afterwards, by name):
   - `surveys_new.csv`: confidence 0.85. Notes the six impossible dates by value and row
     ("6 of 18676 values are not a date: "4/31/1995" (row 5383) …") and keeps the column text.
     `hindfoot_length` is kept as text, but the note gives the wrong reason: 'text column
     containing ["NA"]; add them to na_values by hand …'. The one value that makes it text is
     `19'` (line 19); with `NA` nulled the column is still not a number, and the note does not
     name that value. `weight` 9999 is (rightly) not guessed to mean missing.
   - `plots_new.csv`: 0.95, 24 text columns. No wide-layout note.
   - `species_new.txt`: **not read**. Confidence 0.40, with a warning on stderr and the notes
     "no delimiter or column alignment was found: each line is being read as a single value"
     and "one all-text column: the first row cannot be told apart from the rest". A space is
     not a delimiter the sniffer tries. The one column it does produce has the first field's
     quotes stripped and the others kept (`AB "Amphispiza bilineata" "Bird"`). Loud, not silent.
2. Targets, `tdy fit`:
   - `surveys_new.tdy.sql`, first with `hindfoot_length BIGINT`: refused, correctly and
     exactly — "`hindfoot_length` (BIGINT): reads "hindfoot_length", whose values cannot
     produce that type / row 18: cannot parse "19'": invalid digit found in string". Declared
     TEXT instead and the apostrophe is removed in SQL. `weight BIGINT OPTIONS(na_values =
     '9999')` and `hindfoot_length … na_values = 'NA'` fit with their notes. No review.
   - `plots_new.tdy.sql`: `plot TEXT … from = 'header', keys = 'Plot 1, …, Plot 24'`,
     `plot_type … from = 'cells'`. Fits at once ("plot<-the header of 24 columns  plot_type<-
     the cells of 24 columns"), no review. A target of only the wide pair is accepted.
   - `species_new.tdy.sql`: GAP, three times "no column of this file binds … the file has
     ["col_1"]". The gap report does not say that the frame was a 0.40 guess or that no
     delimiter was found; one has to run `sniff` to learn why there is one column. Settled
     with a hand-written sidecar (`raw/species_new.txt.tdy.toml`: `delimiter = " "`,
     `promote_header`, `method = "manual"`, stamped by `tdy validate --stamp`); then
     "fits (hand-written spec)".
3. `side_complete_new.sql` builds the cleaned table's 13 columns for 1990–2002 from the three
   targets (date split, apostrophe removed, `species_name` split, two left joins).
   `side_check_raw.py`: 18,676 rows expected, 18,676 from tdy, none unmatched on either side
   (multiset of whole rows). Also: all 24 `(plot_id, plot_type)` pairs and all 35 species
   tuples of the published 77–89 table agree with the raw lookups (the script's count of 1
   disagreement is the 357 rows with an empty `species_id`, which have no lookup).

### Side check B — `supplementary_from_cleaned/`

`surveys_complete_77_89.csv` copied to `input/` (not `raw/`), target of three columns
(`weight BIGINT OPTIONS(na_values = 'NA')`), one query (filter, `avg(CASE …)` per plot in the
published column order, `GROUP BY`). One attempt. Header equal in names and order; 18 rows
against 18; 450 cells: 318 equal as numbers or strings, 132 both missing, 0 different, 0
"close". Whole numbers are written `52.0` by tdy and `52` by readr; the compare script counts
those as exact after parsing. This is what the outcome would be if the cleaned 77–89 table
were allowed as the source: IDENTICAL.

## A defect found on the way: see SILENT_WRONG.md

My first `surveys_new.tdy.sql` declared `na_values = 'NA'` on `species_id` and `sex` (TEXT).
The raw file writes those as empty, never `NA`, so I removed both options and refitted. tdy
said `fits (existing spec)` and the lock kept `na_values = ["NA"]` on both columns: a retracted
token on a TEXT column goes on nulling. No cell here is affected (neither column holds `NA`),
but on a three-row file it returns NULL for a cell that says `NA`, silently
(`repro_na_retraction/`). The stale lock is kept as
`surveys_new.tdy.lock.stale_retraction_example`; `surveys_new.tdy.lock` was written by a fit
with no earlier lock present, and side check A was re-run on it (same result).

## Not verified

- That `ratdat`'s data equals what the lesson files hold (the package is not on disk).
- The retraction defect for tokens other than `NA`, and on non-TEXT columns.
- Nothing was run with a model backend.
