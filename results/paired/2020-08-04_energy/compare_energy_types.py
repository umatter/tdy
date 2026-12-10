"""compare <published.csv> <tdy.out.csv>: column names and order, key set, then every non-key cell.
Key: (country, type). Strings exact; numbers exact (float equality after parsing) or within 1e-9
relative, counted separately; 'NA' and '' are both missing."""
import csv, sys, math
KEY = ("country", "type"); NUM = ("2016", "2017", "2018"); STR = ("country_name", "level")
def load(p):
    with open(p, newline="") as f:
        r = csv.DictReader(f); cols = r.fieldnames; d = {}
        for row in r:
            k = tuple(row[c] for c in KEY); assert k not in d, k; d[k] = row
    return cols, d
ca, a = load(sys.argv[1]); cb, b = load(sys.argv[2])
print("columns published", ca); print("columns tdy      ", cb, "| same names and order:", ca == cb)
print("rows published", len(a), "rows tdy", len(b), "keys only in published", len(a.keys() - b.keys()),
      "keys only in tdy", len(b.keys() - a.keys()))
miss = lambda v: v in ("", "NA")
exact = close = diff = nulls = 0; bad = []
for k in sorted(a.keys() & b.keys()):
    for c in STR + NUM:
        x, y = a[k][c], b[k][c]
        if miss(x) or miss(y):
            if miss(x) and miss(y): nulls += 1
            else: diff += 1; bad.append((k, c, x, y))
        elif c in STR:
            if x == y: exact += 1
            else: diff += 1; bad.append((k, c, x, y))
        else:
            fx, fy = float(x), float(y)
            if fx == fy: exact += 1
            elif math.isclose(fx, fy, rel_tol=1e-9): close += 1
            else: diff += 1; bad.append((k, c, x, y))
print("cells compared", exact + close + diff + nulls, "exact", exact, "close(1e-9)", close,
      "both missing", nulls, "different", diff)
for x in bad[:40]: print("DIFF", x)
