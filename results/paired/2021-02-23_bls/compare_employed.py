"""Compare the published employed.csv with tdy's employed.out.csv.
usage: python3 -P compare_employed.py <published> <tdy>
Key: (year, race_gender, industry with carriage returns removed, minor_occupation). Values:
industry and major_occupation (strings, exact), industry_total and employ_n (numbers: exact, or
within 1e-9 relative). NA/empty = missing. The key drops CR because the only key disagreement
found was CRLF (published) against LF (tdy) inside one industry cell; with CR kept in the key
the script reported 132 keys only on each side. The industry cell itself is compared exactly."""
import csv, sys, math
COLS = ['industry','major_occupation','minor_occupation','race_gender','industry_total','employ_n','year']
def miss(v): return v in ('', 'NA')
def load(p):
    with open(p, newline='') as f:
        r = csv.DictReader(f); hdr = r.fieldnames; d = {}
        for row in r:
            k = (row['year'], row['race_gender'], None if miss(row['industry']) else row['industry'].replace('\r', ''), row['minor_occupation'])
            assert k not in d, ('duplicate key', p, k)
            d[k] = row
    return hdr, d
ha, a = load(sys.argv[1]); hb, b = load(sys.argv[2])
print('columns published', ha); print('columns tdy      ', hb); print('column names and order equal:', ha == hb == COLS)
print('rows published', len(a), 'rows tdy', len(b), 'keys only in published', len(a.keys()-b.keys()), 'keys only in tdy', len(b.keys()-a.keys()))
for k in sorted(a.keys()-b.keys(), key=str)[:10]: print('  only published', k)
for k in sorted(b.keys()-a.keys(), key=str)[:10]: print('  only tdy', k)
exact = close = nulls = diff = 0; bad = []
for k in a.keys() & b.keys():
    for c in ('industry', 'major_occupation', 'industry_total', 'employ_n'):
        x, y = a[k][c], b[k][c]
        if miss(x) or miss(y):
            if miss(x) and miss(y): nulls += 1
            else: diff += 1; bad.append((k, c, x, y))
        elif x == y: exact += 1
        elif c in ('industry_total', 'employ_n') and math.isclose(float(x), float(y), rel_tol=1e-9): close += 1
        else: diff += 1; bad.append((k, c, x, y))
print('cells compared', exact+close+nulls+diff, 'exact', exact, 'close(1e-9)', close, 'both missing', nulls, 'different', diff)
for x in sorted(bad, key=str)[:25]: print('  DIFF', x)
