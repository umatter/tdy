"""Compare the published table with tdy's output. Usage: python3 -P compare_<t>.py PUBLISHED TDY_OUT
Key set first, then every non-key cell: strings exact, numbers exact or within 1e-9 relative
(counted separately), NA/empty both missing. Column names and order must match."""
import csv, sys, math, collections
KEY = ['year', 'state', 'county_name', 'pop_category']
NUM = {'population', 'pretrial_population'}
def load(p):
    with open(p, newline='', encoding='utf-8') as f:
        r = csv.reader(f); hdr = next(r); d = {}
        ki = [hdr.index(k) for k in KEY]
        for row in r:
            k = tuple(row[i] for i in ki)
            assert k not in d, ('duplicate key', k)
            d[k] = row
    return hdr, d
def miss(v): return v in ('', 'NA')
ha, a = load(sys.argv[1]); hb, b = load(sys.argv[2])
print('columns equal (names and order):', ha == hb)
if ha != hb: print(' published', ha, '\n tdy      ', hb); sys.exit(1)
only_a = sorted(a.keys() - b.keys()); only_b = sorted(b.keys() - a.keys())
print('rows published', len(a), 'rows tdy', len(b), 'keys only in published', len(only_a), 'only in tdy', len(only_b))
for name, ks, src in (('only in published', only_a, a), ('only in tdy', only_b, b)):
    if ks:
        ents = collections.Counter(k[0] for k in ks)
        pass; 0 and print(' ', name, 'by', KEY[0], ':', dict(ents) if len(ents) <= 40 else list(ents.items())[:40])
st = collections.Counter(); per = collections.defaultdict(collections.Counter); bad = []
for k in a.keys() & b.keys():
    for i, c in enumerate(ha):
        if c in KEY: continue
        x, y = a[k][i], b[k][i]
        if miss(x) and miss(y): r = 'both_missing'
        elif miss(x) or miss(y): r = 'different'
        elif x == y: r = 'exact'
        elif c in NUM:
            fx, fy = float(x), float(y)
            r = 'exact' if fx == fy else 'close' if math.isclose(fx, fy, rel_tol=1e-9) else 'different'
        else: r = 'different'
        st[r] += 1; per[c][r] += 1
        if r == 'different': bad.append((c, k, x, y))
print('cells compared', sum(st.values()), 'exact', st['exact'], 'close(1e-9)', st['close'], 'both missing', st['both_missing'], 'different', st['different'])
for c in ha:
    if c not in KEY: print('  ', c, dict(per[c]))
kinds = collections.Counter((c, x, y) if False else (c,) for c, k, x, y in bad)
if len(kinds) < 60:
    for kk, n in kinds.most_common(): print('  diff kind', kk, n)
for row in sorted(bad)[:25]: print('  ', row)
