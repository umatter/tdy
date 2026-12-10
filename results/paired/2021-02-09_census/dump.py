import sys, openpyxl
p=sys.argv[1]; lim=int(sys.argv[2]) if len(sys.argv)>2 else 10**9
wb=openpyxl.load_workbook(p,data_only=True)
for ws in wb.worksheets:
    print('## sheet',repr(ws.title),ws.dimensions)
    for i,row in enumerate(ws.iter_rows(values_only=True),1):
        if i>lim: break
        print(i,[c for c in row])
