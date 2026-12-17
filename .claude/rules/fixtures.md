---
paths:
  - "gen_fixtures.py"
  - "testdata/gen/**/*"
  - "assets/**/*"
  - "tests/fixtures.rs"
---

# Fixtures and generated assets

`assets/` follows the same rule as `testdata/`: everything but `assets/gen_logo.py` is
generated (`python3 assets/gen_logo.py`, stdlib-only, byte-deterministic) — edit the pixel
definitions in the script, never the SVGs/PNGs. The README references the logo SVGs by
absolute raw-GitHub URL on purpose: the published crate excludes `assets/`, and crates.io
renders the same README.

`testdata/` is generated, never hand-edited — `python3 gen_fixtures.py`. Each generator in
`testdata/gen/` owns a disjoint set of files and documents in its docstring what each file
stresses. `10_declared_size.py` is the odd one out: two of its three files are *meant* to be
refused, and the third is the control proving the refusal does not catch ordinary documents.
`11_drifting_exports.py` is the other: it generates a *pile* rather than a file — twelve
monthly exports that disagree with each other, plus the target that declares what they should
all become. It is the corpus `tdy fit` will be judged on, and three of its twelve files
(Rappen, two-`Betrag`, no-region) exist to be **refused**. Its ground truth is the sum
57'340.00 over the nine that may join. `testdata/large/` is gitignored (perf fixtures, generated on demand).
`tests/e2e.rs::umsatz_spec()` is the hand-written reference spec for `umsatz.xlsx`.
`15_audit_defects.py` is the 2026-09-03 corpus audit's own regression corpus — the three
fixtures its defect fixes reference (`torn_tail_utf8.csv`, `xl_cell_newline.xlsx`,
`xl_money_siblings.xlsx`), committed ad hoc while fixing them and consolidated here so they
regenerate byte-identically like every other fixture, rather than living only as committed
bytes nothing can reproduce.

Generators need `openpyxl` (xlsx/xlsm), `xlwt` (the only pure-Python BIFF8 writer, for
`.xls`) and **`lxml`** — nothing imports lxml, but openpyxl serialises through it when it is
installed and through ElementTree when it is not, and the two disagree (`<tag/>` vs
`<tag />`), so its absence silently rewrites every `.xlsx` in the tree. `09_legacy_formats.py`
skips the `.xls` files with a notice rather than failing if xlwt is absent, and writes its
`.ods` files with stdlib `zipfile`.

Anything that writes a zip must pin entry timestamps *and* patch `dcterms:modified` —
openpyxl rewrites that at save time whatever `wb.properties` says. Getting this wrong is not
cosmetic: it stales the blake3 fingerprint in every sidecar pointing at the file. `umsatz()`
in `gen_fixtures.py` and `08_adversarial.py` both had it wrong until it was fixed; the check
is `python3 gen_fixtures.py` twice and `git status` clean.
