"""Writes the 13 hand-declared sidecars (one per Table A..M of sheet 'Table 1; Table A-M').

tdy keeps one sidecar per file, and a sidecar holds one `range`; the thirteen stacked tables
therefore need thirteen copies of the workbook, raw/table_<L>/<workbook>, each with a sidecar
naming its own range.  What is written by hand per table: the A1 range (row arithmetic:
first table's country-code row is 46, tables are 34 rows apart, 16 rows tall, columns C..R;
Table M holds one country, C..H) and the country codes that become the unpivot's columns.
The country codes are read here with openpyxl only to spell the header names tdy will
promote ("BE 2016"); tdy does the reading of every value.
Run: python3 -P gen_sidecars.py   then   tdy validate <copy> --stamp   for each copy.
"""
import shutil, pathlib, openpyxl
here = pathlib.Path(__file__).resolve().parent
src = here / "raw" / "Electricity_generation_statistics_2019.xlsx"
SHEET = "Table 1; Table A-M"
ws = openpyxl.load_workbook(src, data_only=True)[SHEET]
for i, row in enumerate(range(46, 455, 34)):
    letter = "ABCDEFGHIJKLM"[i]
    codes = [ws.cell(row, c).value for c in (4, 9, 14)]
    codes = [c for c in codes if c]
    last_col = "CHMR"[len(codes)]
    rng = f"C{row}:{last_col}{row + 15}"
    d = here / "raw" / f"table_{letter}"
    d.mkdir(exist_ok=True)
    shutil.copyfile(src, d / src.name)
    vals = ", ".join(f'"{c} {y}"' for c in codes for y in (2016, 2017, 2018))
    (d / (src.name + ".tdy.toml")).write_text(f'''spec_version = 1

[source]
path = "{src.name}"
blake3 = ""
bytes = 0

[provenance]
method = "manual"
tool_version = "0.5.0"
created_at = "2026-12-10T10:45:00Z"

[spec]
confidence = 1.0
notes = ["hand-written: Table {letter}, range {rng} of sheet '{SHEET}'; countries {' '.join(codes)}"]

[spec.extraction]
format = "excel"
sheet_name = "{SHEET}"
range = "{rng}"

# row 1 of the range: country codes in merged cells (fill right); row 2: years and ratio labels
[[spec.transforms]]
op = "promote_header"
rows = 2
join = " "

# the ratio columns ("BE 2017/2016", ...) are left out: not listed, not projected
[[spec.transforms]]
op = "unpivot"
id_columns = ["col_1"]
value_columns = [{vals}]
variable_name = "country_year"
value_name = "gwh"

[[spec.transforms]]
op = "split_column"
source = "country_year"
into = ["country", "year"]
by = {{ kind = "delimiter", value = " " }}

[[spec.columns]]
name = "type"
source = "col_1"
nullable = false
dtype = {{ type = "utf8" }}

[[spec.columns]]
name = "country"
source = "country"
nullable = false
dtype = {{ type = "utf8" }}

[[spec.columns]]
name = "year"
source = "year"
nullable = false
dtype = {{ type = "int64" }}

[[spec.columns]]
name = "gwh"
source = "gwh"
nullable = true
dtype = {{ type = "float64" }}
parse = {{ na_values = ["", ":"] }}
''')
    print(letter, rng, codes)
