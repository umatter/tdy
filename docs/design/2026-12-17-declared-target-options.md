# Declared target options: the piles and checks behind them

What the fixtures of three target options assert, what each was checked against, and what each
leaves unbuilt. Moved from `CLAUDE.md` on 2026-12-17; the rules themselves are in
`.claude/rules/target-options-shape.md`.

## Section labels: the pile and the BLS check

The pile is `testdata/section_labels/` (`22_section_labels.py`): four members fit (one already
long, one a sheet), three are refused, and `tests/section_labels.rs` asserts 25 rows and 435 —
a reader that kept the label rows would count 34. Checked on the study's `bls-2020.xlsx` with
the step added to its hand-written sidecar (three-row header, six sections): 209 rows and the
same sum per section as a Python pass. Not built: nested sections (census `h03a`). The
multi-row header that case needed its sidecar for is the next section.

## `header_rows`: the pile and the BLS check

The pile is `testdata/header_rows/` (`23_header_rows.py`): three members fit (one a sheet with
merged cells and two years side by side), two are refused, and `tests/header_rows.rs` asserts
32 rows and 528 — a planner that also unpivoted `Total` would report 1056. Checked on the
study's six BLS workbooks with **no sidecar**: `header_rows = '3'`, `year`/`major`/`minor` by
row, `from = 'section_labels'` with a pattern — every year-by-section count and sum equal to an
openpyxl pass (36 groups; 228 rows each). Not built: a pile mixing header heights, and a
header repeated above each stacked table with no blank row (census `h03a`, `h08`).

## `ranges`: the pile and the energy-workbook check

The pile is `testdata/ranges/` (`24_ranges.py`): five members, 20 rows, 282 (a reader that took
the percentages too would report 482), one that has outgrown its range, two refused;
`tests/ranges.rs`. Checked on the study's energy workbook with no sidecar: thirteen ranges,
`header_rows = '2'`, `country`/`year` by row — 1,554 cells equal to an openpyxl pass, and both
published tables equal through the study's own SQL and compare scripts. Not built: ranges that
differ between workbooks of one pile, an open-ended range, and locating a table by its title.
