"""Shared comparison for the 2021-02-09 case. Run the per-table compare_<table>.py scripts.

Rows are matched by key. A key may occur several times (the published census tables carry
duplicate keys, see LOG.md): rows under one key are paired in file order when both sides hold
the same number of them; otherwise the key's surplus rows are counted as key-only rows.
Strings exact; numbers exact or within 1e-9 relative (counted separately); NA/empty = missing.
"""
import csv, math, collections

def is_missing(v): return v is None or v in ('', 'NA')

def num(v):
    try: return float(v)
    except ValueError: return None

def load(path, keys):
    with open(path, newline='') as f:
        rd = csv.DictReader(f); cols = rd.fieldnames; rows = list(rd)
    d = collections.OrderedDict()
    for r in rows: d.setdefault(tuple(r[k] for k in keys), []).append(r)
    return cols, rows, d

def cell(x, y):
    mx, my = is_missing(x), is_missing(y)
    if mx or my: return 'both_missing' if (mx and my) else 'different'
    if x == y: return 'exact'
    a, b = num(x), num(y)
    if a is not None and b is not None:
        if a == b: return 'exact'
        if math.isclose(a, b, rel_tol=1e-9): return 'close'
    return 'different'

def compare(pub_rows_d, tdy_rows_d, vals, label=''):
    c = collections.Counter(); bad = []
    only_pub = only_tdy = 0
    for k in list(pub_rows_d.keys()) + [k for k in tdy_rows_d if k not in pub_rows_d]:
        P, T = pub_rows_d.get(k, []), tdy_rows_d.get(k, [])
        n = min(len(P), len(T))
        only_pub += len(P) - n; only_tdy += len(T) - n
        if len(P) != len(T): bad.append(('ROWCOUNT', k, len(P), len(T)))
        for p, t in zip(P[:n], T[:n]):
            for v in vals:
                r = cell(p[v], t[v]); c[r] += 1
                if r == 'different': bad.append((k, v, p[v], t[v]))
    tot = sum(c.values())
    print(f'{label}rows only in published {only_pub}, rows only in tdy {only_tdy}')
    print(f'{label}cells compared {tot}: exact {c["exact"]}, close(1e-9) {c["close"]}, both missing {c["both_missing"]}, different {c["different"]}')
    for b in bad[:12]: print('   ', b)
    if len(bad) > 12: print('    ...', len(bad), 'items in all')
    return c, only_pub, only_tdy, bad

def run(pub, out, keys, vals, fix=None):
    pc, prow, pd = load(pub, keys); tc, trow, td = load(out, keys)
    print('columns published', pc); print('columns tdy      ', tc, '-> same names and order:', pc == tc)
    print('rows published', len(prow), 'rows tdy', len(trow))
    print('distinct keys published', len(pd), 'tdy', len(td), '| keys only in published', len(pd.keys() - td.keys()), 'only in tdy', len(td.keys() - pd.keys()))
    print('duplicate-key rows published', len(prow) - len(pd), 'tdy', len(trow) - len(td))
    print('-- strict comparison (published as it stands)')
    res = compare(pd, td, vals)
    if fix:
        print('-- diagnostic comparison:', fix.__doc__)
        fixed = collections.OrderedDict()
        for r in fix(prow): fixed.setdefault(tuple(r[k] for k in keys), []).append(r)
        compare(fixed, td, vals, label='[diagnostic] ')
    return res
