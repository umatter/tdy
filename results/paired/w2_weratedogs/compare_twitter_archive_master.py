"""Compare a published table with tdy's output as multisets of rows (PROTOCOL.md, Rulings).
usage: python3 -P compare_<table>.py PUBLISHED.csv TDY.out.csv
A row of tdy's output matches a row of the published file once. Rows that match in every cell
are paired first; the rest are paired by PAIR_BY (ids compared as strings) only to say which
cells differ; a row left with no partner counts all its cells as different."""
import csv, sys, math, collections
PAIR_BY = 'tweet_id'
TEXT = {'tweet_id', 'created', 'text', 'weekday', 'name', 'jpg_url', 'breed'}   # never compared as numbers
MISSING = ('', 'NA', 'NaN', 'NULL')

def load(p):
    with open(p, newline='', encoding='utf-8') as f:
        rd = csv.reader(f); header = next(rd); return header, [tuple(r) for r in rd]

def cell(c, x, y):
    """exact | close | missing | reader | diff"""
    mx, my = x in MISSING, y in MISSING
    if mx or my: return 'missing' if mx and my else 'diff'
    if x == y: return 'exact'
    if x.replace('\r\n', '\n') == y.replace('\r\n', '\n'): return 'reader'
    if c not in TEXT:
        try: fx, fy = float(x), float(y)
        except ValueError: return 'diff'
        if fx == fy or math.isclose(fx, fy, rel_tol=1e-9): return 'close'
    return 'diff'

ha, a = load(sys.argv[1]); hb, b = load(sys.argv[2])
print('header equal (names and order):', ha == hb)
if ha != hb: print(' published', ha); print(' tdy      ', hb); sys.exit(1)
print('rows published', len(a), 'rows tdy', len(b))
n = collections.Counter(); bad = collections.defaultdict(list)
def tally(ra, rb):
    ok = True
    for c, x, y in zip(ha, ra, rb):
        k = cell(c, x, y); n[k] += 1
        if k == 'diff': ok = False; bad[c].append((ra[ha.index(PAIR_BY)], x, y))
    return ok
# 1. rows equal in every cell
norm = lambda r: tuple('' if v in MISSING else v for v in r)
pool = collections.defaultdict(list)
for r in b: pool[norm(r)].append(r)
rest_a = []
for r in a:
    l = pool.get(norm(r))
    if l: tally(r, l.pop())
    else: rest_a.append(r)
rest_b = [r for l in pool.values() for r in l]
# 2. the rest, paired by PAIR_BY
i = ha.index(PAIR_BY); byk = collections.defaultdict(list)
for r in rest_b: byk[r[i]].append(r)
only_a = []; rows_diff = 0
for r in rest_a:
    l = byk.get(r[i])
    if l:
        if not tally(r, l.pop(0)): rows_diff += 1
    else: only_a.append(r); n['diff'] += len(ha)
only_b = [r for l in byk.values() for r in l]
print('rows with no partner: published', len(only_a), 'tdy', len(only_b), '| paired rows with a differing cell', rows_diff)
for r in only_a[:10]: print('  only published:', ascii(r)[:200])
for r in only_b[:10]: print('  only tdy:', ascii(r)[:200])
print('cells compared', len(a) * len(ha), 'exact', n['exact'], 'close(1e-9 or same number)', n['close'],
      'both missing', n['missing'], 'reader (CRLF vs LF in a cell)', n['reader'], 'different', n['diff'])
for c, l in bad.items():
    print(' column', c, 'differs in', len(l), 'cells; examples (tweet_id, published, tdy):')
    for e in sorted(l)[:8]: print('   ', ascii(e))
