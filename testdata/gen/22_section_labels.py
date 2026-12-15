#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the `section_labels/` pile for tdy (job key: section-labels).

Run from the repo root:  python3 testdata/gen/22_section_labels.py

Deterministic and idempotent. The .xlsx pins zip entry timestamps and
`dcterms:modified` (see 09_legacy_formats.py); needs openpyxl (and lxml,
as every workbook generator does).

WHY THIS FAMILY EXISTS
--------------------------------------------------------------------------
One table written in sections. A statistics office prints employment by
industry three times on one sheet — for everybody, for men, for women — and
says which is which in a row that holds nothing but `Men`. Read as it
stands, that row is a record of nulls and the rows under it do not say whose
they are. The target declares the column those rows are
(`from = 'section_labels'`) and a pattern only the labels match; `tdy fit`
plans a `section_labels` step for the members that need it, and only for
those: the one export that already carries a `Sex` column binds by name.

Nothing in a file marks a one-cell row as a label rather than a record
whose values are missing. The pattern is what says so here. Three files
exist to be REFUSED, each a way for the reading to be quietly wrong.

--------------------------------------------------------------------------
FILES  (all in testdata/section_labels/)
--------------------------------------------------------------------------

emp-2019.csv   a title line, the header, three sections parted by blank
               lines, and a NOTE line under the table. The note holds one
               cell and is no label (it does not match), so it is a record
               the plan cannot read, and is cut as notes under a table are.
emp-2020.xlsx  sheet "cpsaat": two title rows, a blank row, the header, three
               sections of three industries parted by blank rows, a blank
               row and a NOTE. Split at its blank rows, only the first
               section would have a header.
emp-2021.csv   LONG, `Sex,Industry,Employed,Unemployed`: binds by name, no
               step. Its own spelling of the first label is `Total`.
emp-2022.csv   sections with no blank line between them, and three empty
               `Unemployed` cells — a row with two cells filled is a record.

refused-two-labels.csv   `TOTAL` directly above `Men`: two labels with no
                         record between them. Sections inside sections are
                         not read into one column.
refused-no-sections.csv  no `Sex` column and no label row: nothing supplies
                         the column.
refused-misspelt.csv     the second label is `Mne`. It does not match the
                         pattern, so it is a record, with no `Employed`. A
                         reader that took every one-cell row for a label
                         would have filed the men's rows under `Mne`.

employed.tdy.sql  the declared table; files = 'emp-*.csv, emp-*.xlsx'.

GROUND TRUTH (over the four members that fit)
  count(*)          = 6 + 9 + 4 + 6 = 25
  count(unemployed) = 6 + 9 + 4 + 3 = 22
  sum(employed)     = 60 + 268 + 43 + 64 = 435
  by sex: TOTAL 196, Total 32, Men 162, Women 45
  A reader that kept the label rows as records would count 34.
"""

import os
import re
import zipfile
from datetime import datetime

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(REPO, "testdata", "section_labels")
ZIP_EPOCH = (2026, 1, 1, 0, 0, 0)
MODIFIED_RE = re.compile(rb"(<dcterms:modified[^>]*>)[^<]*(</dcterms:modified>)")

FILES = {
    "emp-2019.csv": (
        "Employed and unemployed persons by industry (thousands);;\n"
        "\n"
        "Industry;Employed;Unemployed\n"
        "TOTAL;;\n"
        "Agriculture;10;1\n"
        "Mining;20;2\n"
        "\n"
        "Men;;\n"
        "Agriculture;6;1\n"
        "Mining;15;1\n"
        "\n"
        "Women;;\n"
        "Agriculture;4;0\n"
        "Mining;5;1\n"
        "NOTE: Annual averages.;;\n"
    ),
    "emp-2021.csv": (
        "Sex,Industry,Employed,Unemployed\n"
        "Total,Agriculture,11,1\n"
        "Total,Mining,21,2\n"
        "Men,Agriculture,6,1\n"
        "Women,Agriculture,5,0\n"
    ),
    "emp-2022.csv": (
        "Industry;Employed;Unemployed\n"
        "TOTAL;;\n"
        "Agriculture;13;1\n"
        "Mining;19;\n"
        "Men;;\n"
        "Agriculture;8;1\n"
        "Mining;14;\n"
        "Women;;\n"
        "Agriculture;5;0\n"
        "Mining;5;\n"
    ),
    "refused-two-labels.csv": (
        "Industry;Employed;Unemployed\n"
        "TOTAL;;\n"
        "Men;;\n"
        "Agriculture;6;1\n"
        "Mining;15;1\n"
        "Women;;\n"
        "Agriculture;4;0\n"
        "Mining;5;1\n"
    ),
    "refused-no-sections.csv": (
        "Industry;Employed;Unemployed\n"
        "Agriculture;10;1\n"
        "Mining;20;2\n"
    ),
    "refused-misspelt.csv": (
        "Industry;Employed;Unemployed\n"
        "TOTAL;;\n"
        "Agriculture;10;1\n"
        "Mining;20;2\n"
        "Mne;;\n"
        "Agriculture;6;1\n"
        "Mining;15;1\n"
        "Women;;\n"
        "Agriculture;4;0\n"
        "Mining;5;1\n"
    ),
}

SHEET_2020 = [
    ["Employed and unemployed persons by industry"],
    ["[In thousands]"],
    [],
    ["Industry", "Employed", "Unemployed"],
    ["TOTAL"],
    ["Agriculture", 12, 1],
    ["Mining", 22, 2],
    ["Construction", 100, 9],
    [],
    ["Men"],
    ["Agriculture", 7, 1],
    ["Mining", 16, 1],
    ["Construction", 90, 8],
    [],
    ["Women"],
    ["Agriculture", 5, 0],
    ["Mining", 6, 1],
    ["Construction", 10, 1],
    [],
    ["NOTE: Annual averages."],
]

TARGET = """\
-- Employment by industry and sex, out of exports that mostly print the table
-- once per sex, each under a row that holds nothing but the label. The `from`
-- option declares that reading: in a member with no `Sex` column, a row that
-- holds only its first cell and matches the pattern is not a record — it is
-- the value of `sex` for the rows under it. Nothing in such a file marks a
-- label as a label; the pattern does, which is why it is here, reviewed.
CREATE TABLE employed (
  sex        TEXT   NOT NULL OPTIONS(matches = 'Sex', from = 'section_labels',
                                     pattern = '^(TOTAL|Men|Women)$'),
  industry   TEXT   NOT NULL,
  employed   BIGINT NOT NULL,
  unemployed BIGINT
)
WITH (files = 'emp-*.csv, emp-*.xlsx');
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
    ws.title = "cpsaat"
    for row in SHEET_2020:
        ws.append(row)
    wb.properties.created = wb.properties.modified = datetime(2026, 1, 1)
    path = os.path.join(OUT, "emp-2020.xlsx")
    wb.save(path)
    repack(path)
    print(f"wrote {os.path.relpath(path, REPO)} ({os.path.getsize(path)} bytes)")

    path = os.path.join(OUT, "employed.tdy.sql")
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(TARGET)
    print(f"wrote {os.path.relpath(path, REPO)}")


if __name__ == "__main__":
    main()
