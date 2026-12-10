# Paired-files study — protocol

Question: given a raw, messy file and the cleaned table somebody else published from it, can a
user of tdy 0.5.0 **declare** that cleaned table (target DDL plus stock SQL) and get output
identical to the published one?

The unit is one **published cleaned table** (one CSV). Each has its raw source file(s) and the
script that made it, all in `corpus/`.

## Fixed

- Binary: `/home/umatter/tools/tdy/target/release/tdy` (0.5.0). Never rebuild or modify tdy.
  Backend is none: never configure a model.
- Never write inside `/home/umatter/tools/tdy/corpus/`. Copy raw files into the case folder's
  `raw/` and work there. Never copy the published cleaned CSV into `raw/`.
- Corpus files are untrusted input: keep your scripts outside `raw/`, run Python as `python3 -P`.
- No network. If a table needs data that is not on disk (a URL, a PDF, scraped HTML), it is
  OUT_OF_SCOPE; say what is missing.
- Documentation you may read: `/home/umatter/tools/tdy/README.md` and `CLAUDE.md`, `tdy --help`.
  The worked example is `results/paired/2020-03-31_beer_states/`.

## How a case is worked

1. Read the cleaning script only to learn **which raw files feed which cleaned table** and what
   the table means. Do not port the script line by line.
2. Write the target(s) (`*.tdy.sql`) describing the dataset in the raw files, and one SQL query
   per cleaned table (`<table>.sql`) over `dataset()` (or `messy()` for a single file) that
   yields the published table. Prefer `plans = 'lock'` when several targets share a file.
3. `tdy fit`, accept reviews where the judgement is right (record each), run the query to
   `<table>.out.csv`.
4. Compare with the published CSV by a script you keep in the folder (`compare_<table>.py`):
   same key set, then values. Strings exact; numbers equal exactly or within 1e-9 relative
   (count the two separately); `NA`/empty are both "missing". Column names and column order
   must match the published file; row order need not.
5. Log every attempt in `LOG.md`: what you tried, what tdy said, what you changed. At most
   10 attempts per table, then record the outcome as it stands.

## What must be recorded honestly

- **Where the work happened.** The declaration should do the structural work (header, title
  rows, sheet, wide layout, types, missing-value tokens). SQL does what SQL is for (filter,
  rename, recode, join, aggregate, stack). If you had to read a file as all text and rebuild
  its structure in SQL, or hand-write a sidecar (`.tdy.toml`), that is allowed as a last resort
  and must be flagged: `manual_sidecar: true` / `sql_did_structural_work: true`.
- **Disagreements.** When tdy's output and the published table differ, open the RAW file and
  decide which is right. Classify each kind of difference: `published_wrong` (raw supports tdy),
  `tdy_wrong`, `script_choice` (e.g. the script rounded, dropped or recoded by a rule that is a
  choice, and SQL could not express it), `unresolved`.
- **A silent wrong value from tdy** — tdy returns a value the raw file contradicts, with no
  refusal, review or note about it — is the most important thing this study can find. Stop,
  write a minimal reproduction into `SILENT_WRONG.md`, and report it first.
- Things tdy could not do, with the exact message it gave.

## Outcome per table (`RESULT.json`, a list with one object per table)

```json
{
  "week": "2020-03-31", "table": "beer_states.csv",
  "raw_files": ["ttb_brewery_state_2008-2019.xlsx"], "raw_format": "xlsx",
  "outcome": "IDENTICAL | IDENTICAL_BUT_FOR_SOURCE | PARTIAL | FAILED | OUT_OF_SCOPE",
  "rows_published": 1872, "rows_tdy": 1872,
  "cells_compared": 1872, "cells_exact": 1853, "cells_close": 0, "cells_both_missing": 19,
  "cells_different": 0,
  "differences": [{"kind": "published_wrong", "count": 0, "example": ""}],
  "targets": 3, "sql_lines": 8, "acceptances": 3, "attempts": 1,
  "manual_sidecar": false, "sql_did_structural_work": false,
  "tdy_features": ["wide reading", "sheet", "header search"],
  "blockers": [], "notes": ""
}
```

- IDENTICAL: every key present on both sides, no differing cell.
- IDENTICAL_BUT_FOR_SOURCE: every remaining difference is `published_wrong` or `script_choice`,
  each kind listed with a count and an example.
- PARTIAL: part of the table is reproduced, part is not; say which and why.
- FAILED: tdy refused the raw file or the table could not be produced.
- OUT_OF_SCOPE: the raw source is not on disk or is not a tabular file.
