"""Shared comparison: header (names+order), key sets, then cells.
Strings exact; numbers exact or within 1e-9 relative (counted separately); NA/empty both missing.
A key that repeats gets its occurrence number appended (file order on both sides)."""
import csv, math
MISSING = ('', 'NA')
def load(path, keycols, rowfilter=None):
    with open(path, newline='') as fh:
        rd = csv.DictReader(fh); header = rd.fieldnames; d = {}; seen = {}
        for r in rd:
            if rowfilter and not rowfilter(r): continue
            k = tuple(r[c] for c in keycols); n = seen.get(k, 0); seen[k] = n + 1
            d[k + (n,)] = r
    return header, d
def num(v):
    try: return float(v)
    except ValueError: return None
def compare(pub_path, tdy_path, keycols, numcols, rowfilter=None, show=40):
    hp, a = load(pub_path, keycols, rowfilter); ht, b = load(tdy_path, keycols)
    print('header equal (names and order):', hp == ht, hp if hp != ht else '', ht if hp != ht else '')
    print('rows published', len(a), 'rows tdy', len(b), '| keys only in published', len(a.keys() - b.keys()), '| only in tdy', len(b.keys() - a.keys()))
    for k in sorted(a.keys() - b.keys())[:show]: print('  only published:', k)
    for k in sorted(b.keys() - a.keys())[:show]: print('  only tdy:', k)
    exact = close = miss = diff = 0; bad = []
    for k in sorted(a.keys() & b.keys()):
        for c in hp:
            if c in keycols: continue
            x, y = a[k][c], b[k].get(c)
            xm, ym = x in MISSING, y in MISSING
            if xm or ym:
                if xm and ym: miss += 1
                else: diff += 1; bad.append((k, c, x, y))
            elif c in numcols:
                fx, fy = num(x), num(y)
                if fx is None or fy is None: diff += 1; bad.append((k, c, x, y))
                elif fx == fy: exact += 1
                elif math.isclose(fx, fy, rel_tol=1e-9): close += 1
                else: diff += 1; bad.append((k, c, x, y))
            elif x == y: exact += 1
            else: diff += 1; bad.append((k, c, x, y))
    print('cells compared', exact + close + miss + diff, '| exact', exact, '| within 1e-9', close, '| both missing', miss, '| different', diff)
    for b_ in bad[:show]: print('  DIFF', b_)
    return bad

import sys
# beer_taxed.csv is PDFs (2008-2017, and 2010 derived from them) plus xlsx (2018-2019).
# Only the xlsx part is in scope: published rows with year >= 2018.
# key: (year, month, type); tax_status, data_type, tax_rate and the four numbers are compared.
compare(sys.argv[1], sys.argv[2], ['year', 'month', 'type'],
        ['month_current', 'month_prior_year', 'ytd_current', 'ytd_prior_year'],
        rowfilter=lambda r: int(r['year']) >= 2018)
