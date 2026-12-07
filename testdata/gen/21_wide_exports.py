#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the `wide_exports/` pile for tdy (job key: wide-exports).

Run from the repo root:  python3 testdata/gen/21_wide_exports.py

Deterministic and idempotent; stdlib only.

WHY THIS FAMILY EXISTS
--------------------------------------------------------------------------
A target that is long where the file is wide. The declared table has one
row per canton and year; three of the exports have one COLUMN per year, as
every report laid out for reading does. The target declares that reading
(`from = 'header'` on the key, `from = 'cells'` on the value) and `tdy fit`
plans an `unpivot` for the members that need it — and only for those: the
one export that is already long binds by name, as it always did.

In a wide file the value column's name appears nowhere, so the declaration
is what says the cells are revenue. What the planner can check, it checks:
which header cells read as the key, that no two are one key, that every
cell under them reads as the value. Four files exist to be REFUSED, each a
way for an unpivot to be quietly wrong.

--------------------------------------------------------------------------
FILES  (all in testdata/wide_exports/)
--------------------------------------------------------------------------

umsatz-a.csv   wide, `Kanton;2021;2022;2023`, three cantons; one blank cell
               (TI 2022), which is a row with a NULL, never a dropped row
umsatz-b.csv   LONG, `Kanton,Jahr,Umsatz`: binds by name, no unpivot
umsatz-c.csv   wide with a `Total` and a `Bemerkung` column: neither header
               reads as a year, so both are left out and the note says so;
               one canton (NE) with both years blank
umsatz-d.csv   wide under a title line

refused-two-measures.csv    `Umsatz 2021;Umsatz 2022;Kosten 2021`: no header
                            cell reads as a year; one unpivot would put
                            revenue and costs in one column
refused-duplicate-year.csv  `2021` twice: two rows per canton and year, and
                            nothing says which holds the value
refused-text-cell.csv       `siehe Bericht` under 2022: not a DECIMAL, and
                            the gap names the column it is in
refused-one-year.csv        one year column: a rename, not a wide table

umsatz.tdy.sql  the declared table; files = 'umsatz-*.csv'.

GROUND TRUTH (over the four members that fit)
  count(*)       = 9 + 2 + 4 + 4 = 19
  count(umsatz)  = 8 + 2 + 2 + 4 = 16
  sum(umsatz)    = 685.50 + 105.25 + 30.00 + 15.00 = 835.75
  A planner that also unpivoted `Total` would report 865.75.
"""

import os

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(REPO, "testdata", "wide_exports")

FILES = {
    "umsatz-a.csv": (
        "Kanton;2021;2022;2023\n"
        "ZH;100.00;120.00;140.50\n"
        "BE;80.00;85.00;95.00\n"
        "TI;30.00;;35.00\n"
    ),
    "umsatz-b.csv": (
        "Kanton,Jahr,Umsatz\n"
        "GE,2021,50.00\n"
        "GE,2022,55.25\n"
    ),
    "umsatz-c.csv": (
        "Kanton;2021;2022;Total;Bemerkung\n"
        "VD;10.00;20.00;30.00;prov\n"
        "NE;;;0.00;\n"
    ),
    "umsatz-d.csv": (
        "Umsatz nach Kanton (CHF)\n"
        "Kanton;2024;2025\n"
        "LU;7.00;8.00\n"
        "UR;0.00;0.00\n"
    ),
    "refused-two-measures.csv": (
        "Kanton;Umsatz 2021;Umsatz 2022;Kosten 2021\n"
        "ZH;100.00;120.00;70.00\n"
        "BE;80.00;85.00;60.00\n"
    ),
    "refused-duplicate-year.csv": (
        "Kanton;2021;2021;2022\n"
        "ZH;100.00;101.00;120.00\n"
        "BE;80.00;81.00;85.00\n"
    ),
    "refused-text-cell.csv": (
        "Kanton;2021;2022\n"
        "ZH;100.00;120.00\n"
        "BE;80.00;siehe Bericht\n"
    ),
    "refused-one-year.csv": (
        "Kanton;2021;Kommentar\n"
        "ZH;100.00;ok\n"
        "BE;80.00;ok\n"
    ),
}

TARGET = """\
-- Revenue per canton and year, out of exports that mostly carry one COLUMN
-- per year. The two `from` options declare that reading: in a member with
-- neither a `jahr` nor an `umsatz` column, the header cells that read as
-- BIGINT are the years and the cells under them are the revenue. Nothing in
-- such a file says "Umsatz" — this declaration does, which is why it is here,
-- reviewed, and not something the planner may assume.
CREATE TABLE umsatz (
  kanton TEXT          NOT NULL,
  jahr   BIGINT        NOT NULL OPTIONS(from = 'header'),
  umsatz DECIMAL(12,2)          OPTIONS(from = 'cells')
)
WITH (files = 'umsatz-*.csv');
"""


def main():
    os.makedirs(OUT, exist_ok=True)
    for name, text in FILES.items():
        path = os.path.join(OUT, name)
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)
        print(f"wrote {os.path.relpath(path, REPO)} ({os.path.getsize(path)} bytes)")
    path = os.path.join(OUT, "umsatz.tdy.sql")
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(TARGET)
    print(f"wrote {os.path.relpath(path, REPO)}")


if __name__ == "__main__":
    main()
