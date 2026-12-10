# 2020-01-07 australia — log

Script `australia_fires.R`:
- `tmax.*.daily.csv` + `tmin.*.daily.csv` (14 files, 7 stations) -> `temperature.csv`. Each file names its
  station once, in a first data row `,,009021,"PERTH AIRPORT"` with no date; all other rows are
  `date,temp,,`. The script fills site down, drops the dateless row, takes `temp_type` from the file
  name (min/max) and `city_name` = first word of the site name (so `PORT`, `KENT`).
- `IDCJAC0009_*_Data.csv` (7 files) -> `rainfall.csv`, joined to a 7-row station lookup typed in the script.
- Not used by either table: fire_nrt_M6_94771.csv, MODIS_*.csv, majorIncidents JSON, oz_heat.rda,
  weather_station_ids.txt (not copied).

## temperature.csv

Attempt 1 (only attempt).
- `temps.tdy.sql`: `date DATE`, `temperature DOUBLE` with `matches` naming both header spellings
  (`maximum temperature (degC)`, `minimum temperature (degC)`), `site_number TEXT`, `site_name TEXT`,
  `provenance = 'true'`, `plans = 'lock'`.
- `tdy fit temps.tdy.sql` -> `14 of 14 file(s) fit`, `14 member(s) share 2 plan(s)`, no review, no notes
  (`fit_temps_1.txt`).
- `temperature.sql`: the station row of each member is joined back to that member's dated rows on
  `_member` (this is the script's `fill(site_name)`), dateless rows filtered, `temp_type` from `_member`
  (`raw/tmin.%`), `city_name = split_part(site_name, ' ', 1)`.
- `compare_temperature.py` (key `site_name, temp_type, date`): header equal, 528278 = 528278 rows, key sets
  equal, 2641390 cells: 2637925 exact, 3465 both missing, 0 different.

Where the work happened: the fill-down of the station name is done in SQL (a self-join on `_member`),
because a target cannot declare `fill_down` (it exists only as a sidecar transform) and cannot declare
`source_name` either. Flagged `sql_did_structural_work: true`. No sidecar was written. The alternative
would have been 14 hand-written sidecars with `fill_down` + `source_name`; not tried.

## rainfall.csv

Attempt 1 (only attempt).
- `rain.tdy.sql`: `station_code TEXT` (leading zeros), `year BIGINT`, `month TEXT`, `day TEXT` (published
  keeps `01`), `rainfall DOUBLE`, `period BIGINT`, `quality TEXT`; `Product code` left out.
- `tdy fit rain.tdy.sql` -> `7 of 7 file(s) fit`, one shared plan, no review, no notes (`fit_rain_1.txt`).
- `rainfall.sql`: LEFT JOIN to the script's lookup as a `VALUES` list (city, lat, long, station name).
- `compare_rainfall.py` (key `station_code, year, month, day`): header equal, 179273 = 179273 rows, key
  sets equal, 1972003 cells: 1833682 exact, 138321 both missing, 0 different.

Outcome: both IDENTICAL. No acceptances.
