"""Writes the hand-specified sidecars raw/bls-YYYY.xlsx.tdy.toml (method = "manual").

Why a sidecar at all: the table has a three-row header (year / major occupation / minor
occupation) over a wide layout, which tdy 0.5.0's planner does not compose (README: "A header
in two rows ... still a sidecar written by hand"), and its header cells contain commas, which
neither `matches` nor `keys` can spell.

The spec is the same for every year: read A4:M132, promote the three header rows joined with
"|", unpivot the eleven occupation columns. Only the header strings differ per workbook, so
this script copies them from the workbook's header cells (rows 4-6, upper rows filled right,
as promote_header does). tdy checks them: a name that is not a column of the promoted header
is refused by `tdy validate --stamp`.
Run: python3 -P gen_sidecars.py ; then tdy validate raw/bls-YYYY.xlsx --stamp
"""
import json, openpyxl
for y in range(2015, 2021):
    ws = openpyxl.load_workbook(f"raw/bls-{y}.xlsx").worksheets[0]
    assert ws.title == "cpsaat17" and ws.max_row == 134 and ws.max_column == 13, (y, ws.dimensions)
    assert ws["A132"].value == "Public administration" and (ws["A133"].value or "") == ""
    assert str(ws["A134"].value).startswith("NOTE:")
    rows = [[c.value for c in r] for r in ws.iter_rows(min_row=4, max_row=6)]
    for r in rows[:2]:                      # upper header rows fill right
        for i in range(1, 13):
            if r[i] is None: r[i] = r[i - 1]
    names = ["|".join(str(r[i]) for r in rows if r[i] is not None) for i in range(13)]
    q = lambda s: json.dumps(s, ensure_ascii=False)
    with open(f"raw/bls-{y}.xlsx.tdy.toml", "w", newline="") as f:
        f.write(f'''spec_version = 1

[source]
path = "bls-{y}.xlsx"
blake3 = ""
bytes = 0

[provenance]
method = "manual"
tool_version = "0.5.0"
created_at = "2026-12-10T11:00:00Z"

[spec]
confidence = 1.0
notes = ["hand-written: three header rows (year | major occupation | minor occupation) joined with '|', eleven occupation columns unpivoted; rows 1-3 (title) and 133-134 (blank, NOTE) outside the range"]

[spec.extraction]
format = "excel"
sheet_name = "cpsaat17"
range = "A4:M132"

[[spec.transforms]]
op = "promote_header"
rows = 3
join = "|"

[[spec.transforms]]
op = "unpivot"
id_columns = [{q(names[0])}, {q(names[1])}]
value_columns = [{", ".join(q(n) for n in names[2:])}]
variable_name = "occupation"
value_name = "employ_n"

[[spec.columns]]
name = "industry"
source = {q(names[0])}
nullable = true
dtype = {{ type = "utf8" }}

[[spec.columns]]
name = "industry_total"
source = {q(names[1])}
nullable = true
dtype = {{ type = "int64" }}

[[spec.columns]]
name = "occupation"
nullable = false
dtype = {{ type = "utf8" }}

[[spec.columns]]
name = "employ_n"
nullable = true
dtype = {{ type = "int64" }}
''')
