#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the `header_rows/` pile for tdy (job key: header-rows).

Run from the repo root:  python3 testdata/gen/23_header_rows.py

Deterministic and idempotent. The .xlsx pins zip entry timestamps and
`dcterms:modified` (see 09_legacy_formats.py); needs openpyxl (and lxml,
as every workbook generator does).

WHY THIS FAMILY EXISTS
--------------------------------------------------------------------------
A header in two rows. A statistics office prints the year once, in a cell
merged over that year's quarters, and the quarters in the row under it.
Read with one header row, either the year row is a title that is skipped —
and two years side by side are two columns both called `Q1` — or the
quarter row is a record. The target declares the header's height
(`header_rows = '2'`) and which row each key is in (`row = '1'` the year,
`row = '2'` the quarter); `tdy fit` finds the two rows, joins them for the
names (`2021 Q1`), and plans an `unpivot` that reads each key from its own
row of the header — never by splitting the joined name.

Nothing in a file says how many of its leading rows are header: one row of
names over a row of values and two rows of header look the same. So the
height is declared, never inferred, and it is a statement about every
member: two files exist to be REFUSED.

--------------------------------------------------------------------------
FILES  (all in testdata/header_rows/)
--------------------------------------------------------------------------

sales-2019.csv      the header at the top: `;2019;;;;` over
                    `Region;Q1;Q2;Q3;Q4;Total`. `Total` is under 2019 too,
                    and is no quarter: it is left out, with a note.
sales-2020.csv      a title line above the header and a `Source:` line under
                    the table. The source line holds one cell and no amount,
                    so it is cut as notes under a table are.
sales-2021-22.xlsx  sheet "Sales": two title rows, a blank row, the header
                    with `Region` merged down both rows and each year merged
                    over `Q1 | Q2 | Total`, a blank row, three regions, a
                    blank row and a source line. Two years side by side: the
                    quarter alone would be the same key twice.

refused-one-row.csv   `Region;Q1;Q2;Q3;Q4` in one row. Promoted with the row
                      under it, no column would be called `Region`; the
                      member is not this dataset's layout.
refused-same-key.csv  2023 over `Q1 | Q2 | Q1 | Q2` (the second pair should
                      have been under 2024): two columns that are one key.

sales.tdy.sql  the declared table; files = 'sales-*.csv, sales-*.xlsx'.

GROUND TRUTH (over the three members that fit)
  count(*)    = 12 + 8 + 12 = 32
  sum(amount) = 142 + 164 + 222 = 528
  by year: 2019 142, 2020 164, 2021 105, 2022 117
  A reader that also unpivoted the `Total` columns would report 1056.
"""

import os
import re
import zipfile
from datetime import datetime

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(REPO, "testdata", "header_rows")
ZIP_EPOCH = (2026, 1, 1, 0, 0, 0)
MODIFIED_RE = re.compile(rb"(<dcterms:modified[^>]*>)[^<]*(</dcterms:modified>)")

FILES = {
    "sales-2019.csv": (
        ";2019;;;;\n"
        "Region;Q1;Q2;Q3;Q4;Total\n"
        "Bern;10;11;12;13;46\n"
        "Vaud;20;21;22;23;86\n"
        "Uri;1;2;3;4;10\n"
    ),
    "sales-2020.csv": (
        "Sales by region and quarter (thousands);;;;;\n"
        ";2020;;;;\n"
        "Region;Q1;Q2;Q3;Q4;Total\n"
        "Bern;14;15;16;17;62\n"
        "Vaud;24;25;26;27;102\n"
        "Source: cantonal offices;;;;;\n"
    ),
    "refused-one-row.csv": (
        "Region;Q1;Q2;Q3;Q4\n"
        "Bern;1;2;3;4\n"
        "Vaud;5;6;7;8\n"
    ),
    "refused-same-key.csv": (
        ";2023;;;\n"
        "Region;Q1;Q2;Q1;Q2\n"
        "Bern;1;2;3;4\n"
        "Vaud;5;6;7;8\n"
    ),
}

SHEET_2021_22 = [
    ["Sales by region and quarter"],
    ["[In thousands]"],
    [],
    ["Region", 2021, None, None, 2022, None, None],
    [None, "Q1", "Q2", "Total", "Q1", "Q2", "Total"],
    [],
    ["Bern", 18, 19, 37, 20, 21, 41],
    ["Vaud", 28, 29, 57, 30, 31, 61],
    ["Uri", 5, 6, 11, 7, 8, 15],
    [],
    ["Source: cantonal offices"],
]
MERGED = ["A4:A5", "B4:D4", "E4:G4"]

TARGET = """\
-- Sales by region, year and quarter, out of exports whose header is two rows:
-- the year in a cell over its quarters, the quarters under it. `header_rows`
-- declares the height — nothing in a file says how many of its leading rows
-- are header — and `row` says which row each key is in. `Total` sits under a
-- year too and is not listed in `keys`, so it is left out.
CREATE TABLE sales (
  region  TEXT   NOT NULL OPTIONS(matches = 'Region'),
  year    BIGINT NOT NULL OPTIONS(from = 'header', row = '1'),
  quarter TEXT   NOT NULL OPTIONS(from = 'header', row = '2', keys = 'Q1, Q2, Q3, Q4'),
  amount  BIGINT NOT NULL OPTIONS(from = 'cells')
)
WITH (files = 'sales-*.csv, sales-*.xlsx', header_rows = '2');
"""


def repack(path):
    """Pin zip stamps and dcterms:modified; see 09_legacy_formats.py."""
    tmp = path + ".tmp"
    with zipfile.ZipFile(path) as zin:
        entries = [(i.filename, zin.read(i.filename)) for i in zin.infolist()]
    entries = [
        (n, MODIFIED_RE.sub(rb"\g<1>2026-01-01T00:00:00Z\g<2>", d)
         if n == "docProps/core.xml" else d)
        for n, d in entries
    ]
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as zout:
        for n, d in entries:
            info = zipfile.ZipInfo(n, date_time=ZIP_EPOCH)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 0
            info.external_attr = 0o644 << 16
            zout.writestr(info, d)
    os.replace(tmp, path)


def main():
    from openpyxl import Workbook

    os.makedirs(OUT, exist_ok=True)
    for name, text in FILES.items():
        path = os.path.join(OUT, name)
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)
        print(f"wrote {os.path.relpath(path, REPO)} ({os.path.getsize(path)} bytes)")

    wb = Workbook()
    ws = wb.active
    ws.title = "Sales"
    for row in SHEET_2021_22:
        ws.append(row)
    for cells in MERGED:
        ws.merge_cells(cells)
    wb.properties.created = wb.properties.modified = datetime(2026, 1, 1)
    path = os.path.join(OUT, "sales-2021-22.xlsx")
    wb.save(path)
    repack(path)
    print(f"wrote {os.path.relpath(path, REPO)} ({os.path.getsize(path)} bytes)")

    path = os.path.join(OUT, "sales.tdy.sql")
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(TARGET)
    print(f"wrote {os.path.relpath(path, REPO)}")


if __name__ == "__main__":
    main()
