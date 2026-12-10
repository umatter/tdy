# Multiset comparison per PROTOCOL.md rulings. usage: python3 -P compare_dat.py published/dat.csv dat.out.csv
import csv, sys, math
from collections import Counter
MISS = {'', 'NA', 'NaN', 'NULL'}
def load(p):
    with open(p, newline='') as f:
        r = list(csv.reader(f))
    return r[0], r[1:]
def cell_eq(a, b):
    if a in MISS and b in MISS: return 'missing'
    if a == b: return 'exact'
    try:
        x, y = float(a), float(b)
    except ValueError:
        return None
    if x == y: return 'exact_num'   # e.g. 122 vs 122.0: same number, different rendering
    return 'close' if math.isclose(x, y, rel_tol=1e-9) else None
ph, pr = load(sys.argv[1]); th, tr = load(sys.argv[2])
print('header equal (names and order):', ph == th, ph, th)
cnt = Counter(); pool = list(tr); unmatched = []
for row in pr:
    hit = None
    for i, cand in enumerate(pool):
        ks = [cell_eq(a, b) for a, b in zip(row, cand)]
        if len(row) == len(cand) and all(ks): hit = (i, ks); break
    if hit is None: unmatched.append(row); cnt['different'] += len(row)
    else:
        pool.pop(hit[0]); cnt.update(hit[1])
print('rows published', len(pr), 'rows tdy', len(tr))
print('cells compared', len(pr) * len(ph), dict(cnt))
print('published rows with no partner', len(unmatched), 'tdy rows left over', len(pool))
for r in unmatched[:20]: print('  pub only', r)
for r in pool[:20]: print('  tdy only', r)
