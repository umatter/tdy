"""Compare every case's saved tdy output with the published table, one rule for all.

Independent of the per-case compare scripts: rows are compared as multisets after mapping
'' and NA to missing and numbers to nine significant digits. Needs corpus/ and the cases'
*.out.csv (run each case's SQL first; the outputs are not tracked).
"""
import csv,json,glob,os,sys,collections
csv.field_size_limit(10**9)
ROOT=os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); TT=ROOT+"/corpus/90_supplemental/tidytuesday/source/data"
def canon(v):
    if v is None or v=='' or v=='NA': return None
    try:
        f=float(v)
        if f!=f: return None
        return '%.9g'%f
    except ValueError: return v
def load(p):
    with open(p,newline='',encoding='utf-8',errors='surrogateescape') as f:
        r=csv.reader(f); h=next(r); return h,collections.Counter(tuple(canon(x) for x in row) for row in r)
for f in sorted(glob.glob(ROOT+'/results/paired/*/RESULT.json')):
    case=os.path.dirname(f); name=os.path.basename(case)
    for r in json.load(open(f)):
        t=r['table']; week=r.get('week') or name[:10]
        pub=f"{TT}/{week[:4]}/{week}/{t}"
        outs=[f"{case}/{t[:-4]}.out.csv", f"{case}/out.csv"]
        out=next((o for o in outs if os.path.exists(o)),None)
        if r['outcome']=='OUT_OF_SCOPE': continue
        if not out or not os.path.exists(pub): print(f"{name:26s} {t:28s} MISSING out={out} pub={os.path.exists(pub)}"); continue
        ha,a=load(pub); hb,b=load(out)
        onlya=sum((a-b).values()); onlyb=sum((b-a).values())
        print(f"{name:26s} {t:28s} {r['outcome'][:9]:9s} hdr {'=' if ha==hb else 'DIFF'} rows {sum(a.values()):>8}/{sum(b.values()):>8} only_pub {onlya:>6} only_tdy {onlyb:>6}  (agent: diff {r.get('cells_different')})")
