---
paths:
  - "scripts/**/*"
  - "results/**/*"
  - "tests/corpus.rs"
---

# The corpus, the Pollock benchmark and the paired-files study

**The paired-files study and what it fixed (2026-12-10).** `results/paired/` (tracked, but for
the raw copies and tdy's outputs) holds the study: for a published cleaned table whose raw files
and cleaning script are in the corpus, write the target(s) and one SQL query that describe the
cleaned table, run tdy on the raw files, compare with the published CSV cell for cell
(`PROTOCOL.md`; one folder per case with `LOG.md` and `RESULT.json`). First wave, 0.5.0, twelve
tidytuesday weeks: of 32 tables in scope, 22 identical and 5 identical but for a published error
or a reader difference; 17 of those 27 by declaration and ordinary SQL, the rest through
hand-written sidecars or structural SQL (section-label rows, multi-row headers over wide
layouts, tables side by side).

**tdy is scored on an external benchmark.** `scripts/download_pollock.sh` and
`scripts/run_pollock.py` run the Pollock data-loading benchmark (VLDB 2023,
2,290 files each with one isolated deviation from RFC 4180) through Pollock's
own metrics, so the numbers compare with the paper; it writes `results/pollock/`
(its summary and per-file rows are tracked, see `results/README.md`). Last run (2026-09-07, after the
compression guard and the long-form change; identical to the run before them):
2,287 of 2,290 load, record F1 0.991 (tying duckdbparse), cell precision 0.996
against recall 0.942 — tdy emits more cells than the source and almost never a
wrong one, which is `PadNulls` widening rather than dropping. Re-run 2026-09-30 after
regions, on the rebuilt binary: the summary is byte-identical to the 2026-09-07 run. It found two defects nothing else
had, so re-run it after touching extraction or framing.

`scripts/download_corpus.sh` clones twenty-six public data-wrangling exercise repositories
into `corpus/` (gitignored, ~7 GB, 9,881 files). `TDY_CORPUS=corpus cargo test --release --test
corpus -- --nocapture` sweeps them: never panic, never hang, anything read confidently is
reproducible, plus a survey. `--release` is not optional: the per-file time assertion is
calibrated on an optimised build, and unoptimised calamine takes ~95 s over a 10 MB workbook
the release build reads in ~6 s. Nothing in CI sees it, so anything it *finds* has to become a
fixture in `testdata/` — that is what `12_late_surprises.py` is. The 2026-09-03 sweep's own
findings live in `gap_reports/AUDIT_FINDINGS.md` (gitignored, like every `gap_reports/`
report); its fixtures are `15_audit_defects.py` (`fixtures.md`).

The current corpus survey is in `docs/design/2026-12-17-measurements.md`.
