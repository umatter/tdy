#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the `ranges/` pile for tdy (job key: ranges).

Run from the repo root:  python3 testdata/gen/24_ranges.py

Deterministic and idempotent. The .xlsx pin zip entry timestamps and
`dcterms:modified` (see 09_legacy_formats.py); needs openpyxl (and lxml,
as every workbook generator does).

WHY THIS FAMILY EXISTS
--------------------------------------------------------------------------
Several tables on one sheet, beside each other and among tables that are
something else. The split at blank rows parts tables that are stacked; it
cannot part two that share their rows, and it cannot know that the table of
percentages under them is not more of the same — the header is the same, and
the cells are numbers. Where the tables are is something a person sees, so
the target says it: `ranges = 'B3:D5, F3:H5'`, one member per range.

A range is written for the file as it was. `grown-2025.xlsx` is the next
edition, one row longer: the range ends inside the table, and the member
waits on a person instead of losing the row in silence.

--------------------------------------------------------------------------
FILES  (all in testdata/ranges/)
--------------------------------------------------------------------------

offices-2021.csv    a wide table in a text file: the option is about
                    workbooks, and this member is read as it always was.
offices-2022.xlsx   sheet "Data": a title in B1, `Region | 2021 | 2022` at
                    B3:D5 and again at F3:H5, and a table of percentages
                    under the same header at B8:D10.
offices-2024.xlsx   the same places, for 2023 and 2024.

grown-2025.xlsx         as offices-2022, with a third office in row 6,
                        directly under B3:D5. Fits, and waits for review.
refused-empty.xlsx      a sheet whose cells are elsewhere: nothing in F3:H5.
refused-two-sheets.xlsx sheets "Data" and "Notes": the target does not say
                        which sheet the ranges are on.

offices.tdy.sql  the declared table; files = 'offices-*.csv, offices-*.xlsx'.

GROUND TRUTH (five members: the csv, and two per workbook)
  count(*)    = 4 + 8 + 8 = 20
  sum(amount) = 50 + 36 + 196 = 282
  A reader that also took the percentages would add 4 rows and 100 for each
  workbook: 28 rows, 482.
"""

import os
import re
import zipfile
from datetime import datetime

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(REPO, "testdata", "ranges")
ZIP_EPOCH = (2026, 1, 1, 0, 0, 0)
MODIFIED_RE = re.compile(rb"(<dcterms:modified[^>]*>)[^<]*(</dcterms:modified>)")

CSV = "Region;2019;2020\nBern;11;12\nVaud;13;14\n"


def tables(y0, y1, v, extra=()):
    """The cells of one sheet: (first row, first column, rows)."""
    head = ["Region", y0, y1]
    return [
        (1, 2, [["Sales by office (thousands)"]]),
        (3, 2, [head, ["Bern", v, v + 1], ["Vaud", v + 2, v + 3], *extra]),
        (3, 6, [head, ["Genf", v + 4, v + 5], ["Jura", v + 6, v + 7]]),
        (8, 2, [head, ["Bern", 10, 20], ["Vaud", 30, 40]]),
    ]


WORKBOOKS = {
    "offices-2022.xlsx": {"Data": tables(2021, 2022, 1)},
    "offices-2024.xlsx": {"Data": tables(2023, 2024, 21)},
    "grown-2025.xlsx": {"Data": tables(2025, 2026, 1, extra=[["Uri", 50, 60]])},
    "refused-empty.xlsx": {"Data": [(1, 2, [["Region", 2021, 2022]]), (3, 2, [["Region", 2021, 2022], ["Bern", 1, 2]])]},
    "refused-two-sheets.xlsx": {"Data": tables(2021, 2022, 1), "Notes": [(1, 1, [["Compiled by the office"]])]},
}

TARGET = """\
-- Sales per region and year. In the workbooks the table is printed twice on
-- one sheet, side by side, above a table of percentages under the same header:
-- `ranges` says which cells are this dataset, and each range is a member of
-- its own (`offices-2022.xlsx#1`, `#2`). It says nothing about the csv.
CREATE TABLE offices (
  region TEXT   NOT NULL OPTIONS(matches = 'Region'),
  year   BIGINT NOT NULL OPTIONS(from = 'header'),
  amount BIGINT NOT NULL OPTIONS(from = 'cells')
)
WITH (files = 'offices-*.csv, offices-*.xlsx', ranges = 'B3:D5, F3:H5');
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


def write(name, text):
    path = os.path.join(OUT, name)
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(text)
    print(f"wrote {os.path.relpath(path, REPO)} ({os.path.getsize(path)} bytes)")


def main():
    from openpyxl import Workbook

    os.makedirs(OUT, exist_ok=True)
    write("offices-2021.csv", CSV)
    for name, sheets in WORKBOOKS.items():
        wb = Workbook()
        wb.remove(wb.active)
        for title, blocks in sheets.items():
            ws = wb.create_sheet(title)
            for top, left, rows in blocks:
                for i, row in enumerate(rows):
                    for j, v in enumerate(row):
                        ws.cell(top + i, left + j, v)
        wb.properties.created = wb.properties.modified = datetime(2026, 1, 1)
        path = os.path.join(OUT, name)
        wb.save(path)
        repack(path)
        print(f"wrote {os.path.relpath(path, REPO)} ({os.path.getsize(path)} bytes)")
    write("offices.tdy.sql", TARGET)


if __name__ == "__main__":
    main()
