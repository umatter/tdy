# For each size workbook: show the runs tdy reported as "not read" and whether any row in them has >1 filled cell.
import openpyxl, re, sys, glob, warnings
warnings.simplefilter('ignore')
txt = open('attempt_size_2.txt').read()
for m in re.finditer(r'(raw/size/\S+) REVIEW.*?\n((?:      note:.*\n)+)', txt):
    f = m.group(1); ws = openpyxl.load_workbook(f).worksheets[0]
    for a, b in re.findall(r'at lines (\d+)–(\d+) was not read', m.group(2)):
        rows = [[c.value for c in r if c.value is not None] for r in ws.iter_rows(min_row=int(a), max_row=int(b))]
        multi = [r for r in rows if len(r) > 1]
        print(f, a, b, 'rows with >1 cell:', len(multi), '| first:', str(rows[0])[:60], '| last:', str(rows[-1])[:50])
    # rows between the title run and the table
    print('   all multi-cell rows:', [r[0].row for r in ws.iter_rows() if sum(c.value is not None for c in r) > 1])
