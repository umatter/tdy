import csv, sys, math, collections
KEY = ('city', 'state', 'city_size', 'mode')
NUM = ('n', 'percent', 'moe')
MISSING = ('', 'NA')
def load(p):
    with open(p, newline='', encoding='utf-8') as f:
        rd = csv.DictReader(f); cols = rd.fieldnames; d = {}
        for r in rd:
            k = tuple(r[c] for c in KEY); assert k not in d, ('duplicate key', k); d[k] = r
    return cols, d
ca, a = load(sys.argv[1]); cb, b = load(sys.argv[2])
print('columns equal (names and order):', ca == cb, ca, cb)
print('published rows', len(a), 'tdy rows', len(b), 'keys only in published', len(a.keys() - b.keys()), 'only in tdy', len(b.keys() - a.keys()))
for k in sorted(a.keys() - b.keys())[:10]: print('  only published', k)
for k in sorted(b.keys() - a.keys())[:10]: print('  only tdy', k)
exact = close = miss = diff = n = 0; bad = collections.defaultdict(list)
for k in a.keys() & b.keys():
    for c in ca:
        if c in KEY: continue          # key columns are equal by construction; counted below
        n += 1; x, y = a[k][c], b[k].get(c)
        if x in MISSING or y in MISSING:
            if x in MISSING and y in MISSING: miss += 1
            else: diff += 1; bad[c].append((k, x, y))
        elif c in NUM:
            fx, fy = float(x), float(y)
            if fx == fy: exact += 1
            elif math.isclose(fx, fy, rel_tol=1e-9): close += 1
            else: diff += 1; bad[c].append((k, x, y))
        elif x == y: exact += 1
        else: diff += 1; bad[c].append((k, x, y))
keycells = len(a.keys() & b.keys()) * len(KEY)
print('non-key cells compared', n, 'exact', exact, 'close(1e-9)', close, 'both missing', miss, 'different', diff)
print('key cells (string-exact by key match)', keycells, '-> total cells', n + keycells, 'total exact', exact + keycells)
for c, v in bad.items():
    print(c, len(v))
    for t in sorted(v)[:15]: print('  ', t)
