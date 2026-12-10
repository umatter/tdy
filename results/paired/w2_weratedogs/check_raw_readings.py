"""Independent check of tdy's reading of the two delimited raw files, cell by cell, against
Python's csv module. usage: python3 -P check_raw_readings.py RAW TDY_OUT.csv DELIM"""
import csv, sys, collections
raw = list(csv.reader(open(sys.argv[1], newline='', encoding='utf-8'), delimiter=sys.argv[3].replace('\\t', '\t')))
out = list(csv.reader(open(sys.argv[2], newline='', encoding='utf-8')))
print('rows raw', len(raw) - 1, 'tdy', len(out) - 1, 'header equal', raw[0] == out[0])
n = collections.Counter(); ex = {}
for ra, rb in zip(raw[1:], out[1:]):
    for c, x, y in zip(raw[0], ra, rb):
        if x == y: n['exact'] += 1
        elif c == 'tweet_id': n['ID DIFFERENT'] += 1; ex.setdefault((c, 'id'), (x, y))
        else:
            try: k = 'same number, other spelling' if float(x) == float(y) else 'DIFFERENT'
            except ValueError: k = 'bool spelling' if x.lower() == y.lower() else 'DIFFERENT'
            n[k] += 1; ex.setdefault((c, k), (x, y))
print(dict(n))
for k, v in ex.items(): print(' ', k, ascii(v)[:200])
