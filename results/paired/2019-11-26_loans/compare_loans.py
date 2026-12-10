import csv, sys, math
NUM = ['starting','added','total','consolidation','rehabilitation','voluntary_payments','wage_garnishments']
def load(p):
    rd = csv.DictReader(open(p, newline='', encoding='utf-8'))
    cols = rd.fieldnames; d = {}
    for r in rd:
        k = (r['agency_name'], int(r['year']), int(r['quarter'])); assert k not in d, k
        d[k] = [None if r[c] in ('', 'NA') else float(r[c]) for c in NUM]
    return cols, d
ca, a = load(sys.argv[1]); cb, b = load(sys.argv[2])
print('columns equal (names and order):', ca == cb, ca if ca != cb else '')
print('published rows', len(a), 'tdy rows', len(b), 'keys only in published', len(a.keys()-b.keys()), 'only in tdy', len(b.keys()-a.keys()))
for k in sorted(a.keys()-b.keys())[:10]: print('  only published', k)
for k in sorted(b.keys()-a.keys())[:10]: print('  only tdy', k)
exact = close = diff = nulls = 0; bad = []
for k in a.keys() & b.keys():
    for c, x, y in zip(NUM, a[k], b[k]):
        if x is None or y is None:
            if x is None and y is None: nulls += 1
            else: diff += 1; bad.append((k, c, x, y))
        elif x == y: exact += 1
        elif math.isclose(x, y, rel_tol=1e-9): close += 1
        else: diff += 1; bad.append((k, c, x, y))
print('cells compared', exact+close+diff+nulls, 'exact', exact, 'both missing', nulls, 'equal to 1e-9', close, 'different', diff)
for x in sorted(bad, key=str)[:40]: print(x)
