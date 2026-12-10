# 2019-09-17 parks — log

Script `parks.R`: `All National Parks Visitation 1904-2016.csv` -> `national_parks.csv`.
`state_pop.csv` and `gas_price.csv` are scraped from HTML (Wikipedia, energy.gov): OUT_OF_SCOPE, not on disk as raw.

Note on the published file: it is not what `parks.R` as committed would write. The script makes a
`date` column from `Year` with `mdy_hms` and keeps `gnis_id, geometry:year_raw`; the published CSV has
`year` (= the raw `YearRaw`, including 386 rows with the literal `Total`), no `date`, no `year_raw`.
The target was written against the published table.

## national_parks.csv

Attempt 1 (only attempt).
- `parks.tdy.sql`: 12 columns bound by `matches`; `year_raw TEXT` (holds `Total`), `visitors BIGINT`,
  `number_of_records BIGINT`. The column is named `year_raw`, not `year`, because the raw file also has a
  `Year` column (a timestamp `1/1/1904 12:00:00 AM`) which a column named `year` would also be looked up as.
- `tdy fit parks.tdy.sql` -> `1 of 1 file(s) fit`, no review, no notes (`fit1.txt`).
- `national_parks.sql`: projection + `year_raw AS year`.
- `compare_national_parks.py` (key `year, unit_name`): header equal, 21560 = 21560 rows, key sets equal,
  258720 cells: 253786 exact, 4934 both missing, 0 different (`compare_national_parks.txt`).

Outcome: IDENTICAL. No acceptance, no sidecar, no structural SQL.
