"""Multiset comparison per PROTOCOL.md Rulings. usage: published out [--drop col,col]
--drop names published columns that are out of scope (not compared; tdy's output must not hold them)."""
import csv, sys, math
from collections import Counter
csv.field_size_limit(10**9)
MISSING = {'', 'NA', 'NaN', 'NULL'}
def load(p):
    with open(p, newline='', encoding='utf-8') as f:
        rows = list(csv.reader(f))
    return rows[0], rows[1:]
def cell_eq(a, b):
    """returns kind: exact / missing / close / reader / None"""
    if a in MISSING and b in MISSING: return 'missing'
    if a == b: return 'exact'
    try:
        x, y = float(a), float(b)
        if x == y or math.isclose(x, y, rel_tol=1e-9): return 'close'
    except ValueError: pass
    if a.replace('\r\n', '\n') == b.replace('\r\n', '\n'): return 'reader'
    return None
def main():
    pub, out = sys.argv[1], sys.argv[2]
    drop = sys.argv[4].split(',') if len(sys.argv) > 4 and sys.argv[3] == '--drop' else []
    ph, pr = load(pub); oh, orows = load(out)
    keep = [i for i, c in enumerate(ph) if c not in drop]
    ph2 = [ph[i] for i in keep]; pr = [tuple(r[i] for i in keep) for r in pr]
    print('published columns compared:', ph2, '| dropped (out of scope):', drop)
    print('tdy columns:', oh, '| names and order match:', ph2 == oh)
    print('rows published', len(pr), 'rows tdy', len(orows))
    orows = [tuple(r) for r in orows]
    # pass 1: exact multiset match
    oc = Counter(orows); rest_p = []
    cnt = Counter()
    for r in pr:
        if oc[r] > 0:
            oc[r] -= 1
            for a in r: cnt['missing' if a in MISSING else 'exact'] += 1
        else: rest_p.append(r)
    rest_o = list(oc.elements())
    # pass 2: pair leftovers under the tolerant equality, else best partner by fewest differing cells
    unmatched = []; diffs = []
    for r in rest_p:
        best = None
        for j, o in enumerate(rest_o):
            if len(o) != len(r): continue
            kinds = [cell_eq(a, b) for a, b in zip(r, o)]
            nd = kinds.count(None)
            if best is None or nd < best[0]: best = (nd, j, kinds)
            if nd == 0: break
        if best is None or best[0] > len(r) // 2:
            unmatched.append(r); cnt['different'] += len(r); continue
        nd, j, kinds = best; o = rest_o.pop(j)
        for k, a, b, c in zip(kinds, r, o, ph2):
            if k is None: cnt['different'] += 1; diffs.append((c, a[:80], b[:80]))
            else: cnt[k] += 1
    print('cells_compared', len(pr) * len(ph2), dict(cnt))
    print('published rows with no partner:', len(unmatched), '| tdy rows left over:', len(rest_o))
    for d in diffs[:20]: print('DIFF', d)
    for u in unmatched[:5]: print('NO PARTNER', [x[:40] for x in u])
    for u in rest_o[:5]: print('TDY EXTRA', [x[:40] for x in u])
main()
