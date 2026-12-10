"""Not a study comparison: checks tdy's reading of the three raw files against an
independent Python pass over the same raw files, and the lookup columns of the published
surveys_complete_77_89.csv against the raw lookups.
usage: python3 -P side_check_raw.py raw side_complete_new.out.csv <published surveys_complete_77_89.csv>"""
import csv, sys, collections
raw, out, pub = sys.argv[1:4]
na = lambda v: '' if v in ('NA', '') else v
sp = {}
for i, line in enumerate(open(raw + '/species_new.txt', newline='')):
    f = next(csv.reader([line.rstrip('\n')], delimiter=' ', quotechar='"'))
    assert len(f) == 3, f
    if i: sp[f[0]] = f
pl = list(csv.reader(open(raw + '/plots_new.csv', newline='')))
plots = {h.replace('Plot ', ''): v for h, v in zip(pl[0], pl[1])}
exp = collections.Counter()
for r in csv.DictReader(open(raw + '/surveys_new.csv', newline='')):
    m, d, y = r['date (mm/dd/yyyy)'].split('/')
    s = sp.get(r['species_id'])
    g = s[1].split(' ') if s else ['', '']
    w = '' if r['weight'] == '9999' else na(r['weight'])
    exp[(r['record_id'], m, d, y, r['plot_id'], na(r['species_id']), na(r['sex']),
         na(r['hindfoot_length']).replace("'", ''), w, g[0], g[1] if len(g) > 1 else '',
         s[2] if s else '', plots[r['plot_id']])] += 1
got = collections.Counter(tuple(r) for r in list(csv.reader(open(out, newline='')))[1:])
print('rows expected', sum(exp.values()), 'tdy', sum(got.values()),
      'unmatched expected', sum((exp - got).values()), 'unmatched tdy', sum((got - exp).values()))
for k in list((exp - got))[:5]: print(' exp', k)
for k in list((got - exp))[:5]: print(' got', k)
print('species names by word count', collections.Counter(len(v[1].split(' ')) for v in sp.values()))
# lookup columns of the published table against the raw lookups
bad_s = bad_p = 0; seen_s = set(); seen_p = set()
for r in csv.DictReader(open(pub, newline='')):
    seen_p.add((r['plot_id'], r['plot_type']))
    if r['species_id'] != 'NA': seen_s.add((r['species_id'], r['genus'], r['species'], r['taxa']))
for k in seen_p: bad_p += plots.get(k[0]) != k[1]
for k in seen_s:
    s = sp.get(k[0]); bad_s += not s or (s[1], s[2]) != (k[1] + ' ' + k[2], k[3])
print('published plot pairs', len(seen_p), 'disagreeing with raw plots_new', bad_p)
print('published species tuples', len(seen_s), 'disagreeing with raw species_new', bad_s)
