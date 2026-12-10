"""Compare the published table with tdy's output: header, key set, then every cell.
usage: python3 -P compare_national_parks.py PUBLISHED.csv TDY.out.csv"""
import csv, sys, math, collections
KEY = ['year', 'unit_name']                 # unique in the published file (asserted below)
NUM = {'number_of_records', 'visitors'}     # compared as numbers; everything else as exact strings
MISSING = ('', 'NA')

def load(p):
    with open(p, newline='', encoding='utf-8', errors='surrogateescape') as f:   # invalid bytes survive, distinct
        rd = csv.reader(f); header = next(rd); rows = list(rd)
    ki = [header.index(k) for k in KEY]
    seen = collections.Counter(); d = {}
    for r in sorted(rows):                  # duplicate keys get an ordinal, in sorted-row order
        k = tuple('' if r[i] in MISSING else r[i] for i in ki); seen[k] += 1
        d[k + (seen[k],)] = r
    return header, d, sum(1 for v in seen.values() if v > 1)

ha, a, dupa = load(sys.argv[1]); hb, b, dupb = load(sys.argv[2])
print('header equal (names and order):', ha == hb)
if ha != hb: print(' published', ha); print(' tdy      ', hb); sys.exit(1)
print('rows published', len(a), 'rows tdy', len(b), '| keys only in published', len(a.keys() - b.keys()),
      'only in tdy', len(b.keys() - a.keys()), '| duplicated keys: published', dupa, 'tdy', dupb)
for k in sorted(a.keys() - b.keys())[:10]: print('  only published:', k)
for k in sorted(b.keys() - a.keys())[:10]: print('  only tdy:', k)
exact = close = nulls = diff = 0; bad = collections.defaultdict(list)
for k in a.keys() & b.keys():
    for c, x, y in zip(ha, a[k], b[k]):
        mx, my = x in MISSING, y in MISSING
        if mx or my:
            if mx and my: nulls += 1
            else: diff += 1; bad[c].append((k, x, y))
        elif x == y: exact += 1
        elif c in NUM:
            try: fx, fy = float(x), float(y)
            except ValueError: diff += 1; bad[c].append((k, x, y)); continue
            if fx == fy: exact += 1
            elif math.isclose(fx, fy, rel_tol=1e-9): close += 1
            else: diff += 1; bad[c].append((k, x, y))
        else: diff += 1; bad[c].append((k, x, y))
print('cells compared', exact + close + nulls + diff, 'exact', exact, 'close(1e-9)', close, 'both missing', nulls, 'different', diff)
for c, l in bad.items():
    print(' column', c, 'differs in', len(l), 'cells; examples (key, published, tdy):')
    for e in sorted(l)[:8]: print('   ', ascii(e))
