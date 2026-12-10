"""tdy's reading of tweet_json.txt (through the hand-written sidecar) against Python's json,
row by row in file order. usage: python3 -P check_json_reading.py raw/tweet_json.txt TDY.csv"""
import csv, json, sys
raw = [json.loads(l) for l in open(sys.argv[1], encoding='utf-8')]
out = list(csv.reader(open(sys.argv[2], newline='', encoding='utf-8')))[1:]
print('rows raw', len(raw), 'tdy', len(out)); bad = 0
for j, r in zip(raw, out):
    want = [j['id_str'], j['created_at'], str(j['retweet_count']), str(j['favorite_count']), j['full_text']]
    if want != r:
        bad += 1
        if bad < 5: print(ascii(want)[:300]); print(ascii(r)[:300])
print('rows differing', bad, '| id != id_str in raw:', sum(str(j['id']) != j['id_str'] for j in raw),
      '| texts with outer whitespace', sum(j['full_text'] != j['full_text'].strip() for j in raw),
      '| texts with a line break', sum('\n' in j['full_text'] for j in raw))
