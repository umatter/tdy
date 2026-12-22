# Measurements and sweeps

Timings, memory and corpus sweeps, each as recorded when it was run. They were kept in `CLAUDE.md`
until 2026-12-17; the rules they support are in `.claude/rules/`. Re-measure before quoting one.

## `tdy draft` → `tdy fit` over the corpus

Swept against the real corpus (draft → fit, scratch copies, 170 CSV piles + 31 multi-sheet
workbooks): every identical-header pile fit unedited (6/6); every overlapping-header pile needed
exactly the declared-absent/exclude edits the comments point at (12/12); and the 152
heterogeneous piles (unrelated files sharing a directory) now get a **grouping note** — draft
clusters files by column-name overlap (Jaccard ≥ 0.5, greedy) and says "these look like N
datasets, draft each group separately" (fires on 147/170 piles, silent on the 23 plausible
datasets). Real multi-sheet workbooks: 15/31 fit unedited, 16/31 refused as ambiguous frames —
correctly, they are one-sheet-per-year/state books where many sheets produce the drafted table.
No crashes, no wrong answers, in either sweep.

## Workbook members: the multi-sheet sweep

**Swept against the corpus** (`scripts/sweep_workbooks.py`, 2026-09-07): of 34 multi-sheet
xlsx/xlsm workbooks, 18 stay a plain member and 16 expand into sheet members — the sixteen the
draft slice had refused as `AmbiguousFrame` — with no refusal, error or timeout. Re-run it after
touching discovery. Re-swept 2026-10-01: 19 plain, 15 expanded, none refused. The solar workbook
the declared-rounding merge (0f81fd3) had refused — a drafted `DECIMAL(38,15)` the fit then
refused for a value's sixteenth place — fits, since the draft now declares that rounding. The
expansion that merge lost stays lost, and rightly: `AssetSubsidies`' second sheet holds 16-place
floats under a `DECIMAL(38,1)` drafted from the first, which the 2026-09-07 sweep expanded by
rounding them to one place in silence (and by unioning a percentages sheet with a dollars one);
declaring the rounding by hand expands it again.

## JSON records: villagerdb, `plans = 'sidecars'`

Swept against villagerdb (release build, symlinked scratch copies): draft → `if_missing =
'null'` only where the draft's plain "in N of M" asks for it (2 for villagers — `birthday`,
`collab`; **none** for items) → fit → `count(*)` equal to the file count, values pinned against
the sources and, for items, three sums equal to a Python pass over the files. **483 villagers**:
draft 1.0 s, fit 2.9 s, refit 0.9 s, count 0.6 s, under 60 MB. **7,443 items**: draft 1.4 s / 43
MB, first fit 92 s / 1.4 GB, refit 32 s, `count(*)` 24 s / 1.1 GB, `--json fit --dry-run` 31 s,
console `.ls` 17 s. None of that is quadratic: it is one 47 KB sidecar per member (121 columns,
each typed one spelling out its whole NA vocabulary) — 335 MB of TOML parsed and fingerprints
checked on every refit, query and listing (`.ls` takes as long with the target moved away).
Those are the numbers with `plans = 'sidecars'`; **Plans in the lock**
(`.claude/rules/plans-in-the-lock.md`) is the slice that took them to 5 s, 6 s and 0.6 s.

## The JSON number reader: the sweep against main, and its cost

Swept against main over 9,678 files (every corpus csv/tsv/json/ndjson/jsonl and every fixture):
one real file moved (`emissions.csv`, two columns written with 18 significant digits,
`25.62775822916507630000` → `DECIMAL(38,20)`) and one fixture (`json_shapes_precision.ndjson`,
three columns → DECIMAL). The whole-file pass costs 1.24× on a 114 MB CSV of four float columns
(2.57 s → 3.18 s, best of three: a raw twin of each float column plus the scan) and nothing
measurable on mixed files. Cost: the common decimal (≤15 significant digits written, a power of
ten within ±22) is laid out directly, pinned against serde_json over random decimals, since
there serde_json's parse is one exactly rounded operation; anything else asks serde_json. A 100
MB NDJSON `count(*)` went 4.5 s → 5.0 s streaming (best of three, a loaded machine), the
7,443-item pile's 24 s did not move, and every corpus JSON file sniffs byte-identically — of
8,136, one file's values changed (`majorIncidents-2020-01-06.json`: 2,828 coordinates written
with 17 significant digits, which a double's shortest rendering cut to 16 — and 320 of which
serde_json's non-roundtrip parse also put one ULP off — now as written).

## Plans in the lock: villagerdb items, both storages

Measured on villagerdb items (7,443 one-record documents, 121 columns), release build, the
same build and machine, two runs each, `plans = 'sidecars'` → `plans = 'lock'`: `count(*)`
over `dataset()` 23.7–24.0 s / 1.15 GB → **5.2–5.4 s / 78 MB** (what is left is building 121
typed columns for one row 7,443 times — §6's next thing); refit 25.7–25.8 s / 1.44 GB →
**6.0–6.1 s / 421 MB**; console `.ls` 16.8–17.4 s → **0.56 s**; first fit 95–114 s / 1.30 GB →
**58.8–59.1 s / 407 MB**; draft 1.6–1.8 s either way. 348 MB of sidecars become a **2.8 MB
lock** (one `[[spec]]`). The pre-slice binary (c17f6ec) on the same machine: first fit
97–101 s, refit 31.4 s, `count(*)` 23.5–23.7 s, `.ls` 16.2 s — the sidecar path is no slower,
and its refit is faster (conformance once per member, not twice; `engine::preview_whole`
lets the magnitude pass reuse a dry run that read the whole member). Count 7,443, nh sell
8,218,228 over 4,167, nl sell 6,193,900, softwood 154 under both storages, equal to a Python
pass over the files. `tests/plans.rs` is the slice's suite.

## The corpus survey

Current state (re-swept 2026-10-02 in release, with a document read as a record: 3 tests
passed in 750 s, no panic or hang): of 9,881 files, 5,009 are read confidently (51%), 4,868
read unsure (49%) and 4 declined; those four are xlsx, still Office `~$` owner-lock stubs,
which is correct. **0 of 1,374 real CSVs declined** (15 before the type-verification work).
The 990 JSON documents the 2026-10-01 sweep declined ("no array of records") are one
object each and are now read as one record; the 4,443 unsure JSON files are unchanged by
design — a lone document that also holds an array keeps its array reading and its doubt,
and it is a pile's target that chooses the record (json: 3,693 read, 4,443 unsure, 0
declined). The 2026-10-01 sweep at 46436b3 had 4,019 confident and 994 declined.
The rise from the 2026-09-04 survey's 3,868 confident files to that 4,019 has one cause, traced per file
over all 1,385 csv/tsv files: all 138 that rose did so between 2026-09-04 and 2026-09-08,
each losing exactly the doubt "nearly every column typed as text", which the September
audit restricted to files whose column names tdy had to invent (`!named_by_file`), and no
file's confidence has moved since.
`OxfordIHTM/messy-data`, which is purpose-built to be hard, lands at 50-75% confidence with
accurate notes, which is the documented tier-2 boundary rather than a defect.

## Streaming `count(*)`, before -> after (MB peak RSS)

Measured `count(*)`: 140 MB / 3M-row CSV 1,676 -> **86 MB**; 190 MB / 2M-line nginx log 1,376 ->
**98 MB**; 987 MB / 21M-row CSV refused -> **88 MB**; 134 MB / 1,000-column CSV 4,156 -> **114
MB**; 138 MB / 1.5M-record NDJSON 2,128 -> **78 MB**. Memory does not track file size or width
any more.

## The hardening pass, a 141 MB CSV

Measured on a 141 MB / 3M-row CSV (release build), before → after the hardening pass:

| | before | after |
|---|---|---|
| `sniff` (16 KB sample + a whole-file type check) | 6.04 s, 1.20 GB RSS | **5.9 s, 55 MB** |
| `sniff --quick` (sample only, no type check) | — | **0.22 s, 24 MB** |
| `count(*)` over the whole file | 6.79 s, 1.40 GB | **2.96 s, 87 MB** |
| same file referenced twice | 2 full parses | 1 (cached, under 64 MB) |

The type check is a full read, which is the point of it — the sample lies (see
`testdata/late_surprise_*`). It costs ~0.3 s on top of the parse when nothing fails.
When something *does* fail, `stream::analyse` locates the offending rows by halving
rather than by asking once per row: a 22 MB export with a few bad cells in several
columns went from 21 s to 0.86 s, with identical rows and counts in the message.

The `count(*)` figure is the streaming executor; `TDY_NO_STREAM=1` on the same file is
3.13 s / 1,676 MB, which is what the materialising path still costs for the formats that
cannot stream.

## One partition for the session (2026-12-22)

Why `provider::session_confined` sets `target_partitions = 1`. Release build, 12 cores, three
settings of the same binary: DataFusion's default (one partition per core), the round-robin
repartition switched off, and one partition. The number is how many **distinct outputs** the
same query gave over the runs; 1 is the only acceptable value.

| query | runs | default | round-robin off | one partition |
|---|---|---|---|---|
| `WHERE` over a `dataset()` of two members | 15 | 2 | 1 | 1 |
| `WHERE` over a 400k-row CSV | 15 | 15 | 1 | 1 |
| the same with `LIMIT 20` | 15 | 6 | 1 | 1 |
| `GROUP BY`, no `ORDER BY` | 15 | 4 | 2 | 1 |
| `sum`, `avg` of a float column, 3M rows | 15 | 3 | 1 | 1 |
| grouped float `sum` with `WHERE` and `ORDER BY`, 3M rows | 15 | 15 | 1 | 1 |
| float `sum` over a self-join, 3M rows | 10 | 2 | 2 | 1 |
| grouped float `sum` over a self-join with `ORDER BY`, 400k rows | 20 | 20 | 7 | 1 |
| float `sum` over a `UNION ALL` of three scans | 20 | 2 | 2 | 2 |
| `LIMIT 5` over that `UNION ALL` | 20 | 3 | 3 | 3 |

The float sums differ in their last digits (`1499961.3012959994`, `…997`); integer and decimal
sums gave one output under every setting. The last two rows are what one partition does not
fix: `UnionExec` has a partition per branch whatever the session says.

Wall time on a 108 MB / 3M-row CSV (the streaming path), seconds, median of five runs (of three
for the last four rows):

| query | default | round-robin off | one partition |
|---|---|---|---|
| `WHERE amount > 9990` | 4.86 | 4.44 | 4.44 |
| three predicates (`LIKE`, arithmetic, `upper`) | 4.60 | 4.55 | 4.64 |
| `GROUP BY region` (6 groups), `sum`, `avg` | 4.77 | 5.04 | 4.53 |
| `WHERE` + `GROUP BY label` (5,000 groups) | 4.69 | 4.70 | 4.19 |
| `ORDER BY ratio DESC LIMIT 10` | 4.27 | 4.21 | 4.72 |
| self-join on a unique key, `count(*)` | 8.93 | 8.97 | 7.68 |
| self-join on `label`, 120M joined rows, `count(*)` | 9.58 | 8.98 | 11.43 |
| `regexp_replace` + `count(DISTINCT …)` + `stddev` | 4.72 | 4.75 | 4.44 |
| `GROUP BY id % 100000` | 4.32 | 4.19 | 4.03 |
| `row_number() OVER (PARTITION BY label ORDER BY ratio)` | 4.71 | 4.15 | 5.08 |

The parse is one partition and about 4.4 s of each row, which is why most rows do not move.
One partition costs 19% on the join that fans out and 8% on the window function. Not measured:
a query over several large files at once, where the default could gain more.
