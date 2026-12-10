"""Multiset comparison under PROTOCOL.md's rulings.
usage: python3 -P compare_surveys_meanweight_species_plot.py <published.csv> <tdy.out.csv>"""
import csv, sys, math
MISSING = {'', 'NA', 'NaN', 'NULL'}
def cell(x, y):
    if x in MISSING or y in MISSING: return 'missing' if (x in MISSING and y in MISSING) else 'diff'
    if x == y: return 'exact'
    try: a, b = float(x), float(y)
    except ValueError: return 'diff'
    if a == b: return 'exact'          # 52 and 52.0: same number, written differently
    return 'close' if math.isclose(a, b, rel_tol=1e-9) else 'diff'
pub = list(csv.reader(open(sys.argv[1], newline=''))); out = list(csv.reader(open(sys.argv[2], newline='')))
print('header equal (names and order):', pub[0] == out[0])
P, O = pub[1:], out[1:]; used = [False] * len(O)
tot = dict(exact=0, close=0, missing=0, diff=0); unmatched = []
for r in P:
    for j, o in enumerate(O):
        if used[j] or len(o) != len(r): continue
        ks = [cell(x, y) for x, y in zip(r, o)]
        if 'diff' not in ks:
            used[j] = True
            for k in ks: tot[k] += 1
            break
    else:
        unmatched.append(r); tot['diff'] += len(r)
print('rows published', len(P), 'rows tdy', len(O), 'published rows without partner', len(unmatched),
      'tdy rows without partner', used.count(False))
print('cells compared', len(P) * len(pub[0]), tot)
for r in unmatched[:5]: print(' unmatched published:', r[:6])
