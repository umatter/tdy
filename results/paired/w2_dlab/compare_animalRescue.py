"""Compare animalRescue.out.csv with the published data/animalRescue.csv (protocol rulings).

Rows are compared as multisets. Missing = '' / NA / NaN / NULL *in the published file*
('' in tdy's output). Numbers: exact as written, else within 1e-9 relative (cells_close).
Strings byte for byte. Unmatched rows are then paired by IncidentNumber (unique in both
files) only to describe WHICH cells differ; a row with no partner counts all its cells.
Usage: python3 -P compare_animalRescue.py [published.csv] [out.csv]
"""
import csv, sys, math, collections, json
PUB = sys.argv[1] if len(sys.argv) > 1 else ('/home/umatter/tools/tdy/corpus/03_course_labs/'
      'dlab_r_data_wrangling/source/data/animalRescue.csv')
OUT = sys.argv[2] if len(sys.argv) > 2 else 'animalRescue.out.csv'
PUB_MISSING = {'', 'NA', 'NaN', 'NULL'}
# The ruling's list would make the literal "NULL" the published PumpCount/PumpHoursTotal
# hold a missing value. Both readings are computed: strict (NULL is a string there, since
# R wrote it as a quoted string) and ruling (NULL is missing).
def load(p):
    with open(p, newline='', encoding='utf-8') as f:
        r = csv.reader(f); h = next(r); return h, [row for row in r]
def cell(a, b, null_is_missing):
    """-> 'exact' | 'close' | 'missing' | 'diff'  (a published, b tdy)"""
    am = a in (PUB_MISSING if null_is_missing else PUB_MISSING - {'NULL'})
    bm = b == '' or (null_is_missing and b == 'NULL')
    if am or bm: return 'missing' if am and bm else 'diff'
    if a == b: return 'exact'
    try:
        x, y = float(a), float(b)
        if x == y or math.isclose(x, y, rel_tol=1e-9): return 'close'
    except ValueError: pass
    return 'diff'
hp, pub = load(PUB); ho, out = load(OUT)
print('header equal:', hp == ho); print('rows published', len(pub), 'rows tdy', len(out))
for mode in (False, True):
    c = collections.Counter(); rest_o = collections.defaultdict(list)
    for row in out: rest_o[row[0]].append(row)
    bad = collections.Counter(); ex = {}; unp = 0
    for row in pub:
        cand = rest_o.get(row[0])
        if not cand: unp += 1; c['diff'] += len(hp); continue
        o = cand.pop(0)
        for name, a, b in zip(hp, row, o):
            k = cell(a, b, mode); c[k] += 1
            if k == 'diff': bad[name] += 1; ex.setdefault(name, (row[0], a, b))
    uno = sum(len(v) for v in rest_o.values())
    print('\nNULL-in-published-is-missing =', mode)
    print(' cells_compared', len(pub) * len(hp), dict(c))
    print(' published rows with no tdy partner', unp, '| tdy rows with no partner', uno)
    for n in bad: print('  differing', n, bad[n], 'e.g. (IncidentNumber, published, tdy)', ex[n])
# multiset check, independent of the pairing above
canon = lambda row: tuple(None if v in ('', 'NA', 'NaN') else v for v in row)
A = collections.Counter(map(canon, pub)); B = collections.Counter(map(canon, out))
print('\nmultiset: only published', sum((A - B).values()), 'only tdy', sum((B - A).values()))
