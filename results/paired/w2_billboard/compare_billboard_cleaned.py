#!/usr/bin/env python3
"""Compare billboard_cleaned.out.csv with the published table as multisets of rows
(PROTOCOL.md, Rulings). Run: python3 -P compare_billboard_cleaned.py"""
import csv, json, sys
from collections import Counter

PUB = "/home/umatter/tools/tdy/corpus/90_supplemental/tidy_data_python/source/data/billboard_cleaned.csv"
OUT = "billboard_cleaned.out.csv"
MISSING = {"", "NA", "NaN", "NULL"}

def load(p):
    with open(p, newline="", encoding="utf-8") as f:
        r = list(csv.reader(f))
    return r[0], r[1:]

def cell(a, b):
    """exact | close | missing | reader | different"""
    if a in MISSING and b in MISSING:
        return "missing"
    if a == b:
        return "exact"
    if a.replace("\r\n", "\n") == b.replace("\r\n", "\n"):
        return "reader"
    try:
        x, y = float(a), float(b)
        if x == y or abs(x - y) <= 1e-9 * max(abs(x), abs(y)):
            return "close"
    except ValueError:
        pass
    return "different"

ph, pr = load(PUB)
oh, orows = load(OUT)
print("header equal:", ph == oh, ph, oh)
if ph != oh:
    sys.exit("column names or order differ")
ncol = len(ph)
counts = Counter()
# 1. exact multiset matching
left = Counter(map(tuple, orows))
unmatched_pub = []
for r in pr:
    t = tuple(r)
    if left[t] > 0:
        left[t] -= 1
        for v in r:
            counts["missing" if v in MISSING else "exact"] += 1
    else:
        unmatched_pub.append(r)
rest = [list(t) for t, n in left.items() for _ in range(n)]
# 2. pair the remainder greedily: the partner with the fewest differing cells
diffs = []
unpaired_pub = 0
for r in unmatched_pub:
    best, bi = None, None
    for i, o in enumerate(rest):
        k = [cell(a, b) for a, b in zip(r, o)]
        d = k.count("different")
        if best is None or d < best[0]:
            best, bi = (d, k), i
    if best is None or best[0] > 2:      # no partner: all cells different
        counts["different"] += ncol
        unpaired_pub += 1
        diffs.append(("NO PARTNER", r, None))
        continue
    o = rest.pop(bi)
    for c, k, a, b in zip(ph, best[1], r, o):
        counts[k] += 1
        if k in ("different", "reader"):
            diffs.append((c, a, b, r))
by = Counter((d[0], d[1], d[2]) if d[0] != "NO PARTNER" else ("NO PARTNER", "", "") for d in diffs)
res = {
    "rows_published": len(pr), "rows_tdy": len(orows),
    "cells_compared": len(pr) * ncol,
    "cells_exact": counts["exact"], "cells_close": counts["close"],
    "cells_both_missing": counts["missing"], "cells_reader": counts["reader"],
    "cells_different": counts["different"],
    "published_rows_without_partner": unpaired_pub, "tdy_rows_left_over": len(rest),
}
print(json.dumps(res, indent=1))
for (c, a, b), n in by.most_common(20):
    print(f"  {n:5d} x column {c}: published {a!r} / tdy {b!r}")
for o in rest[:5]:
    print("  tdy row left over:", o)
