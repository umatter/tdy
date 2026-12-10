"""Writes the hand-written (method = "manual") sidecars for the H-1 and H-2 workbooks.

Why by hand: the header is in two rows (Year / Number / a spanning title, then the fifths), it
repeats above every stacked sub-table with no blank row, and the lines above the first header
('Current Dollars', a race label) are data the query needs, so they cannot be skipped as a title
block. `tdy fit` found no header in these files (see LOG.md). The spec reads the sheet without a
header: 3 title rows and 2 footnote rows are skipped, the two header rows are dropped wherever
they occur by a pattern that spells them exactly (a header spelt or ordered differently is not
dropped and then fails the BIGINT/DOUBLE cast loudly), the value columns are unpivoted, and the
positional names are replaced by the header's own words. Section label rows stay as rows that
hold only `year`. After writing, each is fingerprinted with `tdy validate <file> --stamp`.
"""
import glob, os
HERE = os.path.dirname(os.path.abspath(__file__))
H1_TOP = r"'^Year\tNumber \(thousands\)\tUpper limit of each fifth \(dollars\)\t\t\t\tLower limit\nof top 5\npercent\n\(dollars\)$'"
H1_SUB = r"'^\t\tLowest\tSecond\tThird\tFourth\t$'"
H1_NAMES = ['Lowest', 'Second', 'Third', 'Fourth', 'Lower limit of top 5 percent (dollars)']
H2_TOP = r"'^Year\tNumber \(thousands\)\tShares of aggregate income\t\t\t\t\t$'"
H2_SUB = r"'^\t\tLowest\nfifth\tSecond\nfifth\tThird\nfifth\tFourth\nfifth\tHighest\nfifth\tTop 5\npercent$'"
H2_NAMES = ['Lowest fifth', 'Second fifth', 'Third fifth', 'Fourth fifth', 'Highest fifth', 'Top 5 percent']

def sidecar(path, top, sub, names, value_name, value_out):
    base = os.path.basename(path); sheet = base[:-5]
    cols = [f'col_{i}' for i in range(3, 3 + len(names))]
    rep = ', '.join('{ from = "%s", to = "%s" }' % (c, n) for c, n in zip(cols, names))
    return f'''spec_version = 1

[source]
path = "{base}"
blake3 = ""
bytes = 0

[provenance]
method = "manual"
tool_version = "0.5.0"
created_at = "2026-12-10T11:00:00Z"

[spec]
notes = ["hand-written (gen_sidecars.py): 3 title rows and 2 footnote rows skipped; the two-row header, which repeats above every sub-table, is dropped by exact pattern; section label rows are kept as rows holding only `year`; value columns unpivoted and named from the header's words"]

[spec.extraction]
format = "excel"
sheet_name = "{sheet}"

[[spec.transforms]]
op = "skip_rows"
head = 3
tail = 2

[[spec.transforms]]
op = "drop_rows_matching"
pattern = {top}

[[spec.transforms]]
op = "drop_rows_matching"
pattern = {sub}

[[spec.transforms]]
op = "unpivot"
id_columns = ["col_1", "col_2"]
value_columns = [{', '.join('"%s"' % c for c in cols)}]
variable_name = "quintile_col"
value_name = "{value_name}"

[[spec.columns]]
name = "year"
source = "col_1"
dtype = {{ type = "utf8" }}

[[spec.columns]]
name = "number"
source = "col_2"
dtype = {{ type = "int64" }}

[[spec.columns]]
name = "income_quintile"
source = "quintile_col"
nullable = false
dtype = {{ type = "utf8" }}
parse = {{ replace = [{rep}] }}

[[spec.columns]]
name = "{value_out}"
source = "{value_name}"
dtype = {{ type = "float64" }}
'''

for p in sorted(glob.glob(os.path.join(HERE, 'raw_h01', '*.xlsx'))):
    open(p + '.tdy.toml', 'w').write(sidecar(p, H1_TOP, H1_SUB, H1_NAMES, 'dollars', 'income_dollars'))
for p in sorted(glob.glob(os.path.join(HERE, 'raw_h02', '*.xlsx'))):
    open(p + '.tdy.toml', 'w').write(sidecar(p, H2_TOP, H2_SUB, H2_NAMES, 'share', 'income_share'))
