"""Second wave: compare every saved tdy output with its published table, one rule for all.

Rows as multisets; '' / NA / NaN / NULL are missing; numbers to nine significant digits; a line
break in a cell equal as LF or CR LF. `cols` restricts a PARTIAL table to its in-scope columns.
Needs corpus/ and the cases' *.out.csv (not tracked; rerun each case's SQL).
"""
import csv, os, sys
from collections import Counter
csv.field_size_limit(10**9)
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(HERE)); C = ROOT + "/corpus/"
D = C + "04_pipeline_wrangling/dand_data_wrangling/source/"
CASES = [
 ("w2_billboard/billboard_cleaned.out.csv", C + "90_supplemental/tidy_data_python/source/data/billboard_cleaned.csv", None),
 ("w2_dlab/animalRescue.out.csv", C + "03_course_labs/dlab_r_data_wrangling/source/data/animalRescue.csv", None),
 ("w2_mouse/dat.out.csv", HERE + "/w2_mouse/published/dat.csv", None),
 ("w2_weratedogs/final_tweet_data.out.csv", D + "3) Project 4 - WeRateDogs Twitter/Final Tweet Data.csv", None),
 ("w2_weratedogs/final_dog_data.out.csv", D + "3) Project 4 - WeRateDogs Twitter/Final Dog Data.csv", None),
 ("w2_weratedogs/twitter_archive_master.out.csv", D + "3) Project 4 - WeRateDogs Twitter/twitter_archive_master.csv", None),
 ("w2_dand_movies_jobs/full_movies_reviews.out.csv", D + "2) Rotten Tomatoes Movie Score/full_movies_reviews.csv", None),
 ("w2_dand_movies_jobs/critics_audience_ratings.out.csv", D + "2) Rotten Tomatoes Movie Score/critics_audience_ratings.csv", "out"),
 ("w2_dand_movies_jobs/final_dataframe.out.csv", D + "2) Rotten Tomatoes Movie Score/final_dataframe.csv", "out"),
]
def norm(v):
    v = v.replace("\r\n", "\n")
    if v in ("", "NA", "NaN", "NULL", "nan"): return None
    try:
        f = float(v)
        if v.strip() == v and (len(v.lstrip("-")) < 16 or "." in v or "e" in v.lower()): return "%.9g" % f
    except ValueError: pass
    return v
def read(p):
    with open(p, newline="", encoding="utf-8", errors="surrogateescape") as f:
        r = list(csv.reader(f))
    return r[0], r[1:]
for out, pub, cols in CASES:
    op = os.path.join(HERE, out)
    if not os.path.exists(op): print(out, "MISSING OUTPUT"); continue
    oh, orows = read(op); ph, prows = read(pub)
    if ph and ph[0] == "" : pass
    keep = [h for h in ph if h in oh] if cols == "out" else ph
    if cols is None and oh != ph: print(out, "HEADER DIFFERS", oh[:4], ph[:4]); continue
    oi = [oh.index(h) for h in keep]; pi = [ph.index(h) for h in keep]
    a = Counter(tuple(norm(r[i]) for i in oi) for r in orows); b = Counter(tuple(norm(r[i]) for i in pi) for r in prows)
    only_t = sum((a - b).values()); only_p = sum((b - a).values())
    print(f"{out}: cols {len(keep)}/{len(ph)} rows tdy {len(orows)} pub {len(prows)} unmatched tdy {only_t} pub {only_p}")
