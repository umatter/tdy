import csv,sys,math
def load(p):
    d={}
    for r in csv.DictReader(open(p,newline='')):
        k=(r['state'],int(r['year']),r['type']); assert k not in d,k
        v=r['barrels']; d[k]=None if v in('','NA') else float(v)
    return d
a=load(sys.argv[1]); b=load(sys.argv[2])
print('truth rows',len(a),'tdy rows',len(b),'keys only in truth',len(a.keys()-b.keys()),'only in tdy',len(b.keys()-a.keys()))
exact=close=diff=nulls=0; bad=[]
for k in a.keys()&b.keys():
    x,y=a[k],b[k]
    if x is None or y is None:
        if x is None and y is None: nulls+=1
        else: diff+=1; bad.append((k,x,y))
    elif x==y: exact+=1
    elif math.isclose(x,y,rel_tol=1e-9): close+=1
    else: diff+=1; bad.append((k,x,y))
print('exact',exact,'both null',nulls,'equal to 1e-9',close,'different',diff)
for b_ in sorted(bad)[:25]: print(b_)
