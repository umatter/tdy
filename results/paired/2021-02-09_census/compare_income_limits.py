import sys, os, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # run with python3 -P: the script folder is added by hand
import cmp_lib
KEYS = ['year', 'race', 'dollar_type', 'income_quintile']; VALS = ['number', 'income_dollars']

def fix(rows):
    """published Asian rows relabelled by their position in the file (the script's rep(each = 36) labels the 2nd block of 18 years 'Asian Alone or in Combination'/'Current Dollars' and the 3rd 'Asian Alone'/'2019 Dollars'; the workbook says Asian Alone/Current and Asian Alone or in Combination/2019)"""
    seen = collections.Counter(); out = []
    for r in rows:
        r = dict(r)
        k = tuple(r[c] for c in KEYS); seen[k] += 1
        if r['race'] == 'Asian Alone or in Combination' and r['dollar_type'] == 'Current Dollars' and seen[k] == 2:
            r['race'] = 'Asian Alone'
        elif r['race'] == 'Asian Alone' and r['dollar_type'] == '2019 Dollars' and seen[k] == 1:
            r['race'] = 'Asian Alone or in Combination'
        out.append(r)
    return out

cmp_lib.run(sys.argv[1], sys.argv[2], KEYS, VALS, fix)
