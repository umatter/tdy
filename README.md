<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/umatter/tdy/main/assets/logo-dark.svg">
    <img src="https://raw.githubusercontent.com/umatter/tdy/main/assets/logo-light.svg" alt="tdy — messy files in, tidy tables out" width="330">
  </picture>
</div>

# tdy

Pure SQL over messy files. The structural cleaning — title blocks, two-row
headers, merged cells, regional number formats, subtotal rows, log-line regexes —
lives in an auditable, versionable *parsing spec*, never in your query.

It is for people who receive data as exports — monthly spreadsheets, CSVs
from three systems, logs — and need one typed table they can query, re-run
and defend: every decision about how a file was read is plain text on disk,
and a file that cannot be read safely is refused, not guessed.

tdy is developed at [QAME Lab](https://qamelab.org/software/tdy/).

```sql
SELECT region, month, sum(amount) AS revenue
FROM messy('sales_2025.xlsx')
GROUP BY region, month
ORDER BY region, month
```

```bash
tdy query "SELECT ... FROM messy('sales_2025.xlsx') ..." -o sales.parquet
```

## Install

```bash
cargo install tdy       # puts `tdy` on your PATH (Rust ≥ 1.89)
cargo install tdy-tui   # the workbench that bare `tdy` and `tdy ui` open (optional, separate binary)
```

From a source checkout (e.g. to run the quick start on the repo's example
data), `cargo install --path .` and `cargo install --path tdy-tui` do the
same. This page describes the `main` branch. What the published release does
not have yet is listed under *Unreleased* in [CHANGELOG.md](CHANGELOG.md); to
use it, install from a checkout.

`tdy` with no arguments opens the console (batteries included, no second
install) on a real terminal without `tdy-tui`; with it installed, bare `tdy`
opens the workbench instead, and `tdy console` still reaches the plain
console explicitly — see [The console](#the-console) and
[For humans: `tdy ui`](#for-humans-tdy-ui).

## Quick start

Five minutes, no API key, on data that ships with the repo.

```bash
git clone https://github.com/umatter/tdy.git    # for the example data
cd tdy
```

The example is `testdata/drifting_exports/`: twelve monthly sales exports
from a system that could not keep its own format straight — `1'100.00`
amounts, `31.01.2025` dates, semicolons, then two months as `.xlsx`, one
month in cents instead of whole units, one with two columns both called
`Betrag`, one with no region at all. The exports come from a German-speaking
system, and that is deliberate: apostrophe grouping, day-first dates and
headers that drift between `Betrag`, `Betrag CHF` and `Amount` are the cases
a naive reader gets wrong without noticing. Copy the data files somewhere of
your own, since tdy writes its notes next to them:

```bash
mkdir ~/sales && cp testdata/drifting_exports/2025-* ~/sales && cd ~/sales
```

**1. One file.** Look at January's export first:

```bash
cat 2025-01.csv
```

```
Datum;Region;Betrag
31.01.2025;Ost;1'100.00
31.01.2025;West;1'110.00
31.01.2025;Nord;1'120.00
31.01.2025;Sued;1'130.00
```

Semicolons, day-first dates, and amounts grouped with an apostrophe — three
things a stock CSV reader either gets wrong or hands back as strings. Open
the plain console and ask tdy what it sees — `tdy console`, because with
`tdy-tui` installed a bare `tdy` opens the full workbench instead, which is
step 3's subject:

```bash
tdy console
```

```
tdy> .sniff 2025-01.csv --no-llm
```

It prints the parsing spec it inferred and a preview. Trimmed:

```toml
[spec.extraction]
format = "delimited"
delimiter = ";"

[[spec.columns]]
name = "datum"
source = "Datum"
[spec.columns.dtype]
type = "date"
format = "%d.%m.%Y"

[[spec.columns]]
name = "betrag"
source = "Betrag"
[spec.columns.dtype]
type = "decimal"
scale = 2
[spec.columns.parse]
thousands_separator = "'"
```

```
preview (heuristic method, confidence 0.95):
+------------+--------+---------+
| datum      | region | betrag  |
+------------+--------+---------+
| 2025-01-31 | Ost    | 1100.00 |
| 2025-01-31 | West   | 1110.00 |
| 2025-01-31 | Nord   | 1120.00 |
| 2025-01-31 | Sued   | 1130.00 |
+------------+--------+---------+
```

That spec is now on disk as `2025-01.csv.tdy.toml`, next to the file — plain
text you can read, edit and commit. `messy('2025-01.csv')` in SQL uses it,
so the query sees the tidy table from the preview, never the raw text —
still in the console, a statement ends with `;`:

```
tdy> SELECT count(*) AS rows, sum(betrag) AS total, max(datum) AS datum FROM messy('2025-01.csv');
```

```
+------+---------+------------+
| rows | total   | datum      |
+------+---------+------------+
| 4    | 4460.00 | 2025-01-31 |
+------+---------+------------+
```

1'100 + 1'110 + 1'120 + 1'130 = 4'460, in exact decimal arithmetic rather
than float, and `max()` over `datum` works because it is a real `DATE` —
both because the sidecar says so, and only because it says so.

**2. The whole pile.** Step 1 took one file on its own terms. For a
dataset you go the other way: declare the one table you *want*, and let tdy
prove which files can become it. Start by letting tdy draft that
declaration from the files, still in the console:

```
tdy> .draft 2025-*.csv 2025-*.xlsx
```

```sql
-- Drafted by `tdy draft` from 12 file(s). A DRAFT, not an answer:
-- everything below is what the sniffer measured; only you know which columns
-- mean the same thing and which files do not belong. ...
--
-- NOTE: these files do not look like ONE dataset. By shared column
-- names they group as 4 distinct shapes: ...

CREATE TABLE dataset (
  datum        DATE          OPTIONS(matches = 'Datum'),  -- in 11 of 12 file(s)
  region       TEXT          OPTIONS(matches = 'Region'),  -- in 11 of 12 file(s)
  betrag       DECIMAL(38,2) OPTIONS(matches = 'Betrag'),  -- in 9 of 12 file(s)
  betrag_rp    BIGINT        OPTIONS(matches = 'Betrag Rp.'),  -- in 1 of 12 file(s)
  betrag_2     DECIMAL(38,2) OPTIONS(matches = 'Betrag_2'),  -- in 1 of 12 file(s)
  kundennummer TEXT          OPTIONS(matches = 'Kundennummer'),  -- in 1 of 12 file(s)
  betrag_chf   DECIMAL(38,2) OPTIONS(matches = 'Betrag CHF'),  -- in 1 of 12 file(s)
  date         DATE          OPTIONS(matches = 'Date'),  -- in 1 of 12 file(s)
  amount       DECIMAL(38,2) OPTIONS(matches = 'Amount'),  -- in 1 of 12 file(s)
  discount     BIGINT        OPTIONS(matches = 'Discount')  -- in 1 of 12 file(s)
)
WITH (
  files = '*.csv, *.xlsx',
  date_order = 'dmy'
);
```

Ten columns, because the draft reports every header spelling it found and
refuses to guess that `Datum` and `Date`, or `Betrag`, `Betrag CHF` and
`Amount`, mean the same thing — you know that; it cannot. (Its grouping
note is wrong for the same reason: this *is* one dataset, in four
vocabularies.) Collapsing it to the three columns you mean, each synonym
carried as a `matches` spelling, is the human step. A `CREATE TABLE` typed
at the prompt *is* that declaration, so paste it straight into the console
and tdy writes it beside the data, named after the table:

```
tdy> CREATE TABLE sales (
  month      DATE          NOT NULL OPTIONS(matches = 'Datum, Date, Buchungsdatum'),
  region     TEXT          NOT NULL OPTIONS(matches = 'Region, Kanton, Gebiet'),
  amount     DECIMAL(14,2) NOT NULL OPTIONS(matches = 'Betrag, Betrag CHF, Amount, Umsatz')
)
WITH (
  files      = '2025-*.csv, 2025-*.xlsx',
  date_order = 'dmy'
);
```

```
wrote sales.tdy.sql (3 column(s)) — `.fit sales.tdy.sql` plans the pile onto it
```

You write this once, review it in git like code, and never touch the
files. `.fit` plans every file the glob matches onto it (the `note:` lines
under the members are left out here):

```
tdy> .fit sales.tdy.sql
```

```
sales: 12 file(s) match, 3 declared column(s)

  2025-01.csv              fits      month<-"Datum"  region<-"Region"  amount<-"Betrag"
  ...
  2025-07.csv              GAP
      `amount` (DECIMAL(14,2)): no column of this file binds
          looked for "amount", "Betrag", "Betrag CHF", "Amount", "Umsatz"
          the file has ["Datum", "Region", "Betrag Rp."]
          If one of those supplies it, say so:
            amount DECIMAL(14,2) OPTIONS(matches = '…')
          If none does, this file cannot join the dataset.
  2025-08.csv              GAP
      `amount`: 2 columns of this file match, which is ambiguous
          column 3 named "Betrag" and column 4 named "Betrag"
          tdy will not choose between them — they may well mean different things.
  2025-09.xlsx             fits      month<-"Datum"  region<-"Region"  amount<-"Betrag CHF"
  2025-10.xlsx             fits      month<-"Date"  region<-"Region"  amount<-"Amount"
  2025-11.csv              GAP
      `region` (TEXT): no column of this file binds
          looked for "region", "Region", "Kanton", "Gebiet"
          the file has ["Datum", "Betrag"]
          If one of those supplies it, say so:
            region TEXT OPTIONS(matches = '…')
          If none does, this file cannot join the dataset.
  ...
9 of 12 file(s) fit `sales`.
Error: 3 file(s) cannot reach the declared schema; no lock written. Fix them, exclude them, or widen the target.
```

Nine fit; three are refused with the reason, and **no lock is written**,
because a dataset silently missing three months is the outcome tdy exists
to prevent. July is in cents, August has two `Betrag` columns and does not
say which is meant, November has no region: none of that is tdy's to
decide. Decide it — here, by leaving the three out — with one `exclude`
line in the `WITH` block. Paste the revised declaration at the prompt; an
existing target is never overwritten in one step, so tdy asks for the
statement again — exactly as `.accept` asks twice:

```
tdy> CREATE TABLE sales (
  month      DATE          NOT NULL OPTIONS(matches = 'Datum, Date, Buchungsdatum'),
  region     TEXT          NOT NULL OPTIONS(matches = 'Region, Kanton, Gebiet'),
  amount     DECIMAL(14,2) NOT NULL OPTIONS(matches = 'Betrag, Betrag CHF, Amount, Umsatz')
)
WITH (
  files      = '2025-*.csv, 2025-*.xlsx',
  exclude    = '2025-07.csv, 2025-08.csv, 2025-11.csv',
  date_order = 'dmy'
);
```

```
sales.tdy.sql already exists — repeat the statement (↑ recalls it) to overwrite it, or `.edit sales.tdy.sql`
```

```
tdy> CREATE TABLE sales (   -- ↑ recalls the whole statement; Enter re-runs it
```

```
rewrote sales.tdy.sql (3 column(s)) — `.fit sales.tdy.sql` plans the pile onto it
```

Fit again. All nine fit now, so tdy writes the lock, `sales.tdy.lock`:

```
tdy> .fit sales.tdy.sql
```

```
sales: 9 file(s) match, 3 declared column(s)
  ...
9 of 9 file(s) fit `sales`.
```

And the nine files are one table:

```
tdy> SELECT region, sum(amount) AS total FROM dataset('sales.tdy.sql') GROUP BY region ORDER BY region;
```

```
+--------+----------+
| region | total    |
+--------+----------+
| Nord   | 14380.00 |
| Ost    | 14200.00 |
| Sued   | 14470.00 |
| West   | 14290.00 |
+--------+----------+
```

36 rows, 57'340.00 in total, from nine files in two formats with three
different header vocabularies and two date formats — and every step of how
each one was read is on disk, in git-diffable text, beside the data:
`sales.tdy.sql` (yours), `sales.tdy.lock` (what fit proved, and over which
bytes) and one `*.tdy.toml` per member.

Those member sidecars are also why step 1 no longer replays verbatim:
`.fit` rewrote each one to speak the declaration's vocabulary, so
`messy('2025-01.csv')` now serves `month`, `region` and `amount`, and
`.sniff` keeps a fresh sidecar rather than second-guessing it — showing
`confidence n/a`, because a planned binding is proved, not scored.
`.sniff 2025-01.csv --force` re-infers the file's own view (`datum`,
`betrag`, 0.95 again) — after which `dataset()` refuses that member,
naming the mismatch, until a `.fit` re-plans it. The pile speaks one
vocabulary, or it says so loudly.

**3. Look around.** `tdy ui sales.tdy.sql` opens the same pile in the
workbench, fitted as a dry run, with each refusal next to the file's own
rows (so does `tdy ui` alone, here — `sales.tdy.sql` is the only target in
the directory). Open one of the `.xlsx` members and its raw pane shows the
sheet itself as a grid of the file's own cells — and when a workbook has
several sheets, `[`/`]` pages between them. Point it at a directory with no target, or several, and you
get the same workbench with nothing fitted yet — three panes over the files
themselves, described in [For humans: `tdy ui`](#for-humans-tdy-ui). To
point tdy at your own files, start
with `tdy sniff <file>` or the console's `.sniff <file>`; for a model to
help with the hard cases, see [Two-tier inference](#two-tier-inference) and
`tdy config init`. (The repo keeps the same declaration as
`testdata/drifting_exports/sales.tdy.sql` and `sales_ok.tdy.sql`, with
commentary, for its tests.)

## The idea

Every messy file gets a **sidecar**: `sales_2025.xlsx.tdy.toml`, sitting
next to the raw file, checked into your repo. It records:

- a blake3 fingerprint of the file (stale specs are never silently reused),
- provenance (heuristic / llm / manual, model + prompt version, how many
  bytes the model saw),
- the **ParseSpec**: extraction → ordered structural transforms → typed
  output columns.

`messy('file')` in SQL exposes the file *as if it were already tidy*. SQL
stays pure — the dialect is stock DataFusion, no cleaning functions bolted
on.

## The rule that decides every design question

**tdy never silently produces a wrong value.** Where a file is ambiguous, the
acceptable outcomes are the right answer or a loud error naming the row —
never a plausible-looking wrong number. Concretely, that is why:

- a `thousands_separator` that could also be a decimal point (`.` or `,`)
  must group the integer part in threes, so declaring `,` a thousands
  separator over the continental price `1,5` is an error rather than the
  number `15`. An apostrophe or a space can never be a decimal point, so
  sloppy apostrophe grouping (`1000'000.00`) has exactly one reading and is
  accepted;
- `%Y` requires a four-digit year in the data, so `01/02/25` is an error
  rather than a date in the year 25;
- a column of `01/02/2025`-style dates that fits both day-first and
  month-first order is parsed *and* reported as ambiguous, with the
  confidence dropped below the escalation threshold;
- identifiers with leading zeros (`0234`) and integers too large for `i64`
  stay text instead of quietly losing information;
- money becomes an exact `decimal`, not a float.

## Two-tier inference

1. **Heuristics** (always, instant, deterministic): delimiter and encoding
   detection, title-row skipping, header detection, footer detection,
   per-column type inference including separator conventions (`1'234.56`,
   `1.234,56`, `1,5`), date formats and NA tokens — plus recognition of
   common log formats (nginx/apache, syslog, ISO-timestamped application
   logs) and column-aligned fixed-width reports. Confident result → the spec
   ships with `method = "heuristic"`.
2. **LLM** (only below the confidence threshold, only if configured): the
   model sees a *rendered sample* (never the whole file; Excel is rendered
   as a grid, not zip bytes) plus the heuristic draft, and emits a corrected
   spec. Decoding is grammar-constrained by a JSON Schema derived from the
   same Rust types the executor deserializes, then the result is validated
   and **dry-run against the actual file** before it's accepted; failures
   feed back into a bounded retry loop.

The model emits *instructions, not data* — every byte in your output went
through the deterministic executor, and the instructions are in the sidecar
for review.

**Types are checked, not guessed.** A type inferred from the first 500 rows is
a guess about all the others, and real exports break it routinely — a column
that is an integer for 40,600 rows and then `NA`, a station id that turns
alphanumeric at row 708. So `tdy sniff` reads the whole file and widens any
column whose guess does not hold, saying which values broke it:

```
column `station_id`: kept as text — 5 of 999 values are not an integer:
  "TA1309000067" (row 708), "TA1309000067" (row 845). If those are strays
  rather than data, drop them with a `drop_rows_matching` transform and
  narrow the type by hand.
```

That costs a full read — about 6 s for a 141 MB CSV, 40 s for 987 MB, at
bounded memory — paid once when the sidecar is written rather than on every
query. `tdy sniff --quick` skips it, and records in the sidecar that it did.

It is also why a header sitting in the middle of a file (two exports
concatenated) is handled rather than fatal. A repeat that is *byte-identical*
to the header is provably not data, so it is dropped; one that is merely
similar is reported, never dropped, because discarding rows that fail to parse
is exactly the silent data loss this tool refuses.

**What tier 1 gets you on its own** (the default, with no backend
configured): delimited files with title blocks, footers, quoting, mixed line
endings and any encoding; JSON and NDJSON including a nested records array,
and a JSON document that is one object (read as one record);
nginx/apache, syslog and ISO-timestamped logs; clean fixed-width reports; and
single-row Excel headers. What it does *not* do alone is invent structure —
a two-row merged header that needs unpivoting (a target can
[declare that one](#a-header-in-several-rows-header_rows)), a currency prefix that needs a
`strip` regex, a report with a decorated title block. For those it reports a
confidence below the threshold, says in `notes` what it could not read, and
either escalates to the model or waits for you to write the extraction by
hand. It does not guess and call it a result.

The hardest case measured so far is the decorated fixed-width report
(`testdata/logs_fixed_width_report_ascii.txt`): ruler lines, group headers and
an overflowed numeric field defeat tier 1 *and* both models that otherwise
pass the live suite. Write that extraction by hand — `tdy validate --stamp`
exists for exactly this.

Backends: `none` (default — nothing ever leaves your machine), `local` (any
OpenAI-compatible server: llama.cpp, Ollama, vLLM), `anthropic`, and
`openrouter` (one endpoint in front of many models).

`local` is a promise about *where the server is*, so it is checked rather
than trusted: pointed at a non-loopback `base_url` it counts as remote, and
tdy prints how many bytes are leaving before they do.

```bash
export OPENROUTER_API_KEY=...
tdy sniff sales_2025.xlsx --backend openrouter --model google/gemini-2.5-flash
# note: sending 1169 bytes sampled from sales_2025.xlsx to openrouter (...)
```

The schema goes into the prompt as well as into `response_format`: most
providers do not actually enforce a schema that shape (OpenAI's strict mode
rejects it outright), and a model that has never seen the contract invents
fields. `TDY_MAX_RETRIES` raises the correction budget — each round carries
the exact failure back, so a hard file often converges given a few more.

## The console

`tdy` with nothing after it opens a console, the way `sqlite3` does. SQL
runs as typed; a statement ends with `;` and may span lines. Everything else
is a dot-command, one per CLI subcommand, with the CLI's flags:

```
tdy> .ls
2025-01.csv    sniffed 0.95 (heuristic)
2025-02.csv
sales.tdy.sql  target, no lock
tdy> .sniff 2025-02.csv
tdy> SELECT region, sum(betrag) FROM messy('2025-02.csv') GROUP BY 1;
tdy> .draft 2025-*.csv 2025-*.xlsx --to sales.tdy.sql
tdy> .fit sales.tdy.sql
tdy> .accept sales.tdy.sql 2025-07.csv      # shows the evidence; again to accept
tdy> .output totals.parquet
tdy> SELECT region, sum(amount) FROM dataset('sales.tdy.sql') GROUP BY 1;
```

`.help` lists them. Up recalls history, and with something already typed it
recalls only the lines that start with it — `.sn` then Up finds the last
`.sniff`, past every `.fit` in between. Globs are expanded by the console
itself; every path is confined to the directory the console was started in. The text a command
prints is the same text the subcommand prints — one function produces both,
and a test holds them equal — so nothing you learn in one place is wrong in
the other.

A completed `CREATE TABLE name (…) WITH (…);` statement is a target
declaration, not a query: the console writes it verbatim as `name.tdy.sql`
beside the data, and overwriting an existing target takes the statement
twice — `.accept`'s two-step rule, applied to the console's other write.

Piped input makes it a batch runner: `tdy < setup.tdy` runs the lines and
exits non-zero at the first error. On a real terminal, bare `tdy` opens the
workbench instead when the terminal UI is installed (`tdy console` always
forces this plain console, even then); without `tdy-tui` on `PATH` it prints
a one-line note and falls back to the console shown above.

## Commands

```bash
tdy query "SELECT ... FROM messy('f.xlsx')"        # pretty table to stdout
tdy query "..." -o out.parquet                     # or .csv / .ndjson
tdy query -f "..."                                 # --frozen: CI mode — fresh
                                                    # sidecars required, no
                                                    # inference, no writes
tdy sniff data/export.csv                          # infer + print spec + preview
tdy sniff weird.txt --hint 'nginx access log'      # nudge the LLM tier
tdy sniff f.xlsx --force --no-llm                  # re-run heuristics only
tdy sniff huge.csv --quick                         # skip whole-file type checking
tdy validate data/export.csv                       # spec valid? fingerprint fresh?
                                                    # does it still parse?
tdy validate data/export.csv --stamp               # re-fingerprint a hand-edited
                                                    # spec against the current file
tdy profile data/export.csv                        # what each column holds, over
                                                    # the whole file; writes nothing
tdy draft exports/*.csv > sales.tdy.sql            # scaffold a target from the
                                                    # pile, for you to edit
tdy fit sales.tdy.sql exports/2025-01.csv          # plan a spec that lands on
                                                    # a declared target
tdy fit sales.tdy.sql                              # fit every member, write the lock
tdy check sales.tdy.sql                            # CI gate: is the dataset still
                                                    # exactly what the lock says?
tdy check sales.tdy.sql --against exports/*.csv     # do these sidecars still produce
                                                    # the schema I declared?
tdy schema                                         # the JSON Schema (the grammar)
tdy config init                                    # sample config + location
tdy console                                        # the plain console, always
tdy ui sales.tdy.sql                               # the review loop, on one screen
tdy mcp --root exports/                            # serve the tools over MCP
                                                    # for AI agents (stdio)
```

`sniff`, `fit`, `check` and `profile` take a global `--json` for machine-readable output:
the same facts as the text, structured — a gap comes back with the column, the
names that were tried, the file's own header, and the remedy, so a script or
an agent can act on it instead of re-parsing prose.

Config: `~/.config/tdy/config.toml`, overridable via `TDY_BACKEND`,
`TDY_MODEL`, `TDY_BASE_URL`, `TDY_MAX_RETRIES`, `TDY_API_KEY_ENV` (the *name*
of the variable that holds the key), or `--backend/--model/--base-url`. Execution has two more:
`TDY_NO_STREAM=1` forces the materialising executor, and
`TDY_LAZY_ABOVE_BYTES` sets the size above which a file is scanned lazily
rather than parsed into memory once.

`tdy validate --stamp` is what makes "edit the sidecar by hand" a real
workflow: it keeps your spec and re-computes the fingerprint, so a hand-written
extraction survives the next run.

## Declaring the dataset you want

A sidecar describes a **source**: the shape of a file you have. A **target** is
the opposite — you declare the shape of the data you *want*, in SQL, and point
tdy at a pile of messy files. The quick start does it once; this section is the
detail, and the reasoning behind it is in
[`docs/design/2026-08-30-target-schema.md`](docs/design/2026-08-30-target-schema.md).

```sql
-- exports/sales.tdy.sql
CREATE TABLE sales (
  month      DATE          NOT NULL,
  region     TEXT          NOT NULL,
  amount     DECIMAL(14,2) NOT NULL
)
WITH (files = '2025-*.csv, 2025-*.xlsx', date_order = 'dmy');
```

It is real SQL, parsed by the same parser DataFusion uses. A column is what
reaches the Arrow schema: a name, a type, a nullability. It needs **no date
format**, because that is a property of a file: twelve monthly exports with
twelve different formats all land on one `DATE` column, which is the whole
point. Where the files leave something open that only you know — which header
cells mean this column, what the source writes for "no value", a date layout
tdy does not try — an option says it: `OPTIONS(…)` on the column
([Column options](#column-options)), or `WITH (…)` on the target
([Target options](#target-options)).

Anything a target declares that tdy would not actually enforce is refused
rather than quietly widened, and the error names the spelling that works:
`SMALLINT` (tdy has one 64-bit integer type), `VARCHAR(50)` (one string type,
no length constraint), `TIMESTAMP(3)` (microseconds), `UNIQUE`/`CHECK`
(constraints are not enforced). A `DECIMAL` without an explicit scale is
refused too — it means something different in every dialect, and money is the
wrong place to inherit a default.

`tdy fit` plans a spec for each file that provably lands on that target:

```bash
$ tdy fit sales.tdy.sql 2025-09.xlsx
2025-09.xlsx fits `sales`:
  month            <- "Datum"                  DATE  (%d.%m.%Y)
  region           <- "Region"                 TEXT
  amount           <- "Betrag CHF"             DECIMAL(14,2)
  note: skipped 2 leading row(s) before the header

wrote 2025-09.xlsx.tdy.toml
```

That workbook has a title row and a merged band above the real header, its
amount column is spelt differently from every other month's, and its dates are
day-first — none of which you had to say. An English export in the same folder,
with `Date`/`Amount` and ISO dates, lands on the same three columns.

Because a target names what you *want* and the files are somebody else's
exports, a column may declare the header cells it can be read from:

```sql
amount DECIMAL(14,2) NOT NULL OPTIONS(matches = 'Betrag, Betrag CHF, Amount')
```

Those are declared, in the open, in a diff — because a planner guessing at
synonyms is exactly what this tool does not do. `--propose` does the mechanical
half for you:

```
$ tdy fit sales.tdy.sql 2025-07.csv --propose
  suggestions:
    `amount` (DECIMAL(14,2)):
      could be supplied by:
        "Betrag Rp."  — all 4 sampled value(s) parse as DECIMAL(14,2)
      Type-compatible is not the same as correct — a discount column parses as money too.
      If one of them is right, say so:
        amount DECIMAL(14,2) OPTIONS(matches = 'Betrag, Betrag CHF, Amount, Betrag Rp.')
```

It says a column's values *parse* as the declared type. It never says they mean
the right thing, and it never edits your target.

**What it refuses is the point.** Of the twelve exports in
`testdata/drifting_exports/`, three cannot be fitted and each is a different
way to be quietly wrong:

```
2025-07.csv   `amount`: no column of this file binds
                looked for "amount", "Betrag", "Betrag CHF", "Amount"
                the file has ["Datum", "Region", "Betrag Rp."]

2025-08.csv   `amount`: 2 columns of this file match, which is ambiguous
                column 3 named "Betrag" and column 4 named "Betrag"
                tdy will not choose between them

2025-11.csv   `region`: no column of this file binds
```

The first holds integer cents — it parses, it type-checks, and binding it
would be out by a factor of a hundred with the error invisible in any single
row. The second has a net and a gross column with the same name; taking the
first is right half the time and silent about it. The third is short a column,
and a null-filled `region` would make an aggregate quietly short a month.

Ambiguous dates are refused the same way. `03/04/2025` is March or April and
the file does not say, so it is a gap until the dataset declares
`date_order = 'dmy'`. The test is exact rather than nervous: two formats are
ambiguous only if they **disagree about a value actually in this file**.

The gate underneath:

```bash
$ tdy check exports/sales.tdy.sql --against exports/2025-01.csv
exports/sales.tdy.sql: `sales`, 3 column(s)

exports/2025-01.csv.tdy.toml: CONFORMS

1 of 1 file(s) conform to `sales`.
```

It reads no data. `engine::schema_of` derives a spec's output schema by building
every column over *zero* rows, so comparing it to a declared schema proves —
before a byte is read, for every row the spec will ever emit, on both
executors — that this file produces exactly those columns with exactly those
types. That is a much stronger contract than "the head parsed", and it makes a
useful CI gate on its own: *do the sidecars I already have still produce the
schema my downstream expects?*

Shape is proved; **values are not** — by that comparison. What proves the values
is reading them, and `verify` says how much of the file to read:

```sql
WITH (files = '2025-*.csv', verify = 'full')   -- the default: every row
WITH (files = '2025-*.csv', verify = 'head')   -- the bounded prefix only
```

`verify = 'full'` is the default because the prefix lies. `testdata/late_surprise_*`
is four files reduced from real exports where it does: a `station_id` that is
digits for seven hundred rows and then `TA1309000067`, a `children` column that is
an integer for forty thousand and then `NA`. A plan typed from the head of those
files is a plan that dies mid-query on a file `fit` called fittable. Proving the
declared type on every row is what makes "it fits" mean something, and `'head'`
is there for datasets where that read is too expensive to pay on every fit.

Either way a per-row parse failure, a grouping violation, or a null in a NOT NULL
column is still caught per row, loudly, naming the row, at execution.

With a lock, `tdy check <TARGET>` needs no `--against`: it runs exactly the
checks a query runs — drift, every sidecar present and fresh, every member still
conforming, nothing waiting on a human — and exits non-zero if any of them fail.
That is the one command to put in CI.

`tdy fit` with no file plans every member and records what the globs resolved
to, and then the whole pile is one relation:

```bash
$ tdy fit sales.tdy.sql
sales: 9 file(s) match, 3 declared column(s)
  2025-01.csv    fits    month<-"Datum"  region<-"Region"  amount<-"Betrag"
  …
  2025-10.xlsx   fits    month<-"Date"   region<-"Region"  amount<-"Amount"
9 of 9 file(s) fit `sales`.
wrote sales.tdy.lock

$ tdy query "SELECT region, sum(amount) FROM dataset('sales.tdy.sql') GROUP BY 1"
```

A workbook with one sheet per period is the same pile in one file. `tdy fit`
frames every sheet and tries the declaration against each; when several
produce the declared table, each becomes a member of its own, named
`book.xlsx#Q1`, with its own sidecar beside the workbook (`book.xlsx#Q1.tdy.toml`)
and its own line in the lock. A sheet that does not fit is named in the notes,
`exclude = 'book.xlsx#Cover'` removes one by name, and a sheet added next year
changes the workbook's hash, so it is drift — named — and the next fit picks it
up. A column declared `OPTIONS(from = 'sheet')` holds each member's sheet name.

A file can also stack several tables one above the other — a quarterly report
with one block per region and a summary block underneath, separated by blank
lines. `tdy fit` splits at the blank rows and fits each block on its own; when
there is more than one, every block becomes a member named by its ordinal,
`report.csv#2` for the second, and none of them can join the pile on its own:

```
$ tdy fit q.tdy.sql
q: 3 member(s) match, 3 declared column(s)

  report.csv#1             REVIEW    month<-"Datum"  region<-"Region"  amount<-"Betrag"
      REVIEW: table 1 of 3 in this file, split at blank rows — accept only if it is the same kind of table as the others
      tdy does not accept a value-changing step on its own judgement.
      Accept:  tdy fit q.tdy.sql --accept report.csv#1
  report.csv#2             REVIEW    month<-"Datum"  region<-"Region"  amount<-"Betrag"
      REVIEW: table 2 of 3 in this file, split at blank rows — accept only if it is the same kind of table as the others
      tdy does not accept a value-changing step on its own judgement.
      Accept:  tdy fit q.tdy.sql --accept report.csv#2
  report.csv#3             REVIEW    month<-"Datum"  region<-"Region"  amount<-"Betrag"
      REVIEW: table 3 of 3 in this file, split at blank rows — accept only if it is the same kind of table as the others
      tdy does not accept a value-changing step on its own judgement.
      Accept:  tdy fit q.tdy.sql --accept report.csv#3

3 of 3 member(s) fit `q`.
3 member(s) need a human before they can join. Nothing is wrong with them mechanically — that is the point.
wrote q.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('q.tdy.sql')"
```

A blank line is proof the split is *possible*, not proof the blocks belong
together — a summary block under three regional ones is a different table
that happens to sit in the same file, and only a person can tell the
difference. `tdy fit q.tdy.sql --accept report.csv#2` accepts one block by
name and leaves its siblings waiting; `exclude = 'report.csv#3'` drops one for
good, the same as excluding a whole file or a sheet. A file with exactly one
block after the split — a title row above an otherwise ordinary table, say —
usually never asks: there was only one reading, so it becomes a plain member
with a note, unreviewed.

What the split *discards* is part of its answer, though. A run shorter than
three rows is not a block, so once a window is applied nothing reads those
lines — and a member that quietly answers for part of a file is exactly the
wrong value tdy exists to refuse. Every member says which lines were left
out, in a note the report prints; and a discarded run as wide as the blocks
that were kept — a stray two-row table, a `Total;;1500` footer — waits on a
person, because a blank line cannot say whether those rows were data. A
one-field title banner over a three-field table is not one of those, and
still asks nothing.

A member is named by its path relative to the target — `exports/2025-07.csv`,
not `2025-07.csv` — and that is the name `--accept` takes; an absolute path to
the same file names it too. A lock written by an older tdy from an absolute
`files` glob names its members by absolute path: a query reports that as drift,
and the next fit asks for those members' acceptances again.

Membership lives in the lock, and `dataset()` never expands a glob. That is
the difference between a reproducible dataset and a directory listing: if the
glob were evaluated at query time, the same query over the same declaration
would return a different number the morning after an export landed, with
nothing to point at and nothing to diff.

So a new file is **drift** — the query stops and names it:

```
Error: dataset `sales` is out of date:
  2025-13.csv matches this dataset and is not in the lock — run `tdy fit` to plan it
```

The same for an edited member, a removed one, or a change to the declaration
itself. A comment in the target does *not* invalidate anything: the lock
fingerprints what the declaration **means**, not its bytes, because the point
of writing it in SQL is that it reads like documentation.

### Target options

Everything a target's `WITH (…)` clause may say. An option outside this table is
refused, as is one set twice (`files` and `exclude` excepted: they are lists).
The last column says whether changing the option voids the proofs in the lock
(`target_hash`): an option about what the data *means* does; one about where
tdy keeps its work does not.

| Option | Values | Default | What it says | Voids proofs |
|---|---|---|---|---|
| `files` | comma-separated globs, relative to the target (`"a,b.csv"` for a name holding a comma) | — | which files are members | yes |
| `exclude` | globs, or member names (`book.xlsx#Cover`, `report.csv#3`) | none | members left out on purpose | yes |
| `match` | `'normalized'`, `'exact'` | `'normalized'` | how a header cell is compared with `matches` | yes |
| `date_order` | `'dmy'`, `'mdy'`, `'ymd'` | none | which reading wins when a date's two readings disagree | yes |
| `decimal_separator` | `'.'`, `','` | none | which character is the decimal point in these files | yes |
| `timezone` | a fixed offset (`'+02:00'`, `'UTC'`) | none | the offset every `TIMESTAMP WITH TIME ZONE` column carries | yes |
| `sheet` | a sheet name, as the workbook spells it | none | in a workbook, the one sheet that holds the table; a workbook without it is refused | yes |
| `ranges` | comma-separated cell ranges (`'C46:R61, C80:R95'`) | none | in a workbook, the cells of each table on the sheet; each range is a member — see below | yes |
| `encoding` | an encoding label (`'windows-1252'`, `'shift_jis'`, `'utf-8'`) | none | what a text member that does not state its own encoding is read as — see below | yes |
| `format` | `'delimited'`, `'json'` | none | what a member that is not a workbook is read as, whatever its file name ends in — see below | yes |
| `header_rows` | `'2'` to `'8'` | none | how many rows the header of every delimited or workbook member spans — see below | yes |
| `verify` | `'full'`, `'head'` | `'full'` | how much of a member is read to prove its values | yes |
| `provenance` | `'true'`, `'false'` | `'false'` | add `_member` and `_row` to what `dataset()` returns | yes |
| `plans` | `'sidecars'`, `'lock'` | `'sidecars'` | where each member's plan is kept — see below | **no** |

### Column options

Everything a column's `OPTIONS(…)` may say, each value a quoted string:

```sql
CREATE TABLE sales (
  month  DATE          NOT NULL OPTIONS(matches = 'Datum, Monat'),
  region TEXT                   OPTIONS(if_missing = 'null'),
  amount DECIMAL(14,2) NOT NULL OPTIONS(matches = 'Betrag', round = 'half_away')
)
WITH (files = '2025-*.csv', date_order = 'dmy');
```

An option outside this table is refused, and the refusal lists the ones there
are. Every one of them is part of the lock's fingerprint (`target_hash`), so
declaring, changing or removing one voids the proofs.

| Option | Values | On | What it says | Refused |
|---|---|---|---|---|
| `matches` | comma-separated header cells (keys, in a JSON member) | any column | the cells this column may be read from, besides its own name; compared as `match` says | beside `from = 'file_name'`, `'file_stem'` or `'sheet'` |
| `if_missing` | `'null'` | a nullable column | a member that lacks the column is read with NULL there, with a note and no review | on `NOT NULL`; beside a `from` other than `'section_labels'` |
| `pointer` | a JSON Pointer (`'/nh/sellPrice/value'`) | a column of a JSON member | where inside the bound key's value this column's value lives | without a leading `/`; beside any `from` |
| `round` | `'half_away'` | `DECIMAL` | a value with more fractional digits than the scale is rounded, half away from zero; without it such a value is refused | on another type |
| `format` | a strftime layout (`'%b %d, %Y'`); repeat the option for several | `DATE`, `TIMESTAMP` | the layouts the values are written in; declared, they are the only ones tried — see below | beside `epoch`; `%s` and `%Z`; `%z` off a `TIMESTAMP WITH TIME ZONE`; `%y` without `year_pivot` |
| `year_pivot` | `'0'` to `'100'` | `DATE`, `TIMESTAMP` | the two-digit year from which 19xx begins: `'30'` reads 29 as 2029 and 30 as 1930 | beside `epoch`; beside `format`s of which none reads `%y` |
| `epoch` | `'seconds'`, `'milliseconds'`, `'microseconds'`, `'excel_days'` | `DATE`, `TIMESTAMP` | the values are a count (since 1970, or a spreadsheet's days since 1899-12-30); the only reading tried | beside `year_pivot` or `format`; beside a `from` other than `'section_labels'` |
| `na_values` | comma-separated cells (`'....., x'`) | a nullable column | cells that mean "no value" and are read as NULL, beyond the ones every typed column reads so (empty, `NA`, `n/a`, …); on `TEXT` they are the only ones | on `NOT NULL`; on the `from = 'header'` column; beside `from = 'file_name'`, `'file_stem'` or `'sheet'` |
| `whitespace` | `'keep'` | `TEXT` | the cells are read exactly as written: nothing trimmed, and a cell of only whitespace a value | on another type; on the `from = 'header'` column; beside `from = 'file_name'`, `'file_stem'` or `'sheet'` |
| `from` | `'header'`, `'cells'` | one column each | a member with one column per year is read long: its header cells are the `'header'` column's values, the cells under them the `'cells'` column's | one without the other |
| `keys` | comma-separated header cells (`'Q1, Q2, Q3, Q4'`) | a `from = 'header'` column | which header cells are that column's values, matched as written; required when it is `TEXT` (with `row`, on one such column unless one is typed) | on any other column |
| `row` | `'1'`, `'2'`, … | a `from = 'header'` column, under `WITH (header_rows = 'N')` | which row of the header holds this column's values, counted from the top — see below | without `header_rows`, or past it; on two columns for one row; on one `from = 'header'` column and not the others |
| `from` | `'file_name'`, `'file_stem'`, `'sheet'` | a column the files do not hold | the value is the member's file name, that name without its extension, or its sheet's name; with `pattern`, part of it — see below | beside `matches`, `pointer`, `if_missing`, `epoch`, `na_values` or `whitespace`; on every column of the target |
| `from` | `'section_labels'` | one column | the value is the row that heads each section of the table, a row holding one cell; with `pattern`, only a matching row is one — see below | on a second column; beside `pointer` |
| `pattern` | a regular expression with one capture group at most | beside `from = 'file_name'`, `'file_stem'`, `'sheet'` or `'section_labels'` | the part of the name or label that is the value: the capture group, or the whole match | without such a `from`; with two groups or more |

`matches`, `keys` and `na_values` are lists, and one said twice is one longer
list ([a comma inside an item](#a-comma-inside-a-list-item) is quoted).
`year_pivot`, `epoch`, `pointer`, `row`, `whitespace`, `pattern` and `from` are
refused when set twice, as is the same `format`.

Four of them have a section below: [`format`](#what-a-file-is-and-how-its-dates-are-written-format),
[`from = 'file_name'`](#a-column-the-files-do-not-hold-from--file_name),
[`from = 'section_labels'`](#a-table-printed-in-sections-from--section_labels)
and [`row`](#a-header-in-several-rows-header_rows). The others are explained,
each with a file that needs it, under
[When a file needs a human](#when-a-file-needs-a-human).

### A comma inside a list item

`files`, `exclude`, `matches`, `keys` and `na_values` are comma-separated lists.
A header cell, a missing-value token or a file name that itself holds a comma is
written in double quotes, as a field of a CSV line is:

```sh
printf 'Region,"Sales, net"\nNorth,100.50\nSouth,200.25\n' > q1.csv
cat > sales.tdy.sql <<'SQL'
CREATE TABLE sales (
  region TEXT NOT NULL,
  net    DECIMAL(10,2) NOT NULL OPTIONS(matches = 'Umsatz, "Sales, net"')
) WITH (files = 'q*.csv');
SQL
tdy fit sales.tdy.sql
tdy query "SELECT * FROM dataset('sales.tdy.sql')"
```

```
sales: 1 file(s) match, 2 declared column(s)

  q1.csv                   fits      region<-"Region"  net<-"Sales, net"

1 of 1 file(s) fit `sales`.
wrote sales.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('sales.tdy.sql')"
+--------+--------+
| region | net    |
+--------+--------+
| North  | 100.50 |
| South  | 200.25 |
+--------+--------+
```

A quoted item is kept as written, its outer spaces included, and a quote inside
it is doubled (`"12"" pipe, long"`). Only a `"` that begins an item opens one:
`Rohr 12"` is read as it always was. A quote that is never closed, or text
between the closing quote and the next comma, is refused when the target is
read. `tdy draft` writes such a spelling quoted.

### What text is read as: `encoding`

A text file that is not valid UTF-8 does not say what it is. tdy guesses, says
so, and where the guess is a multi-byte encoding makes the member wait for you:

```sh
printf 'title,artist\n\241Hey!,Julieta Venegas\nMaria Maria,Santana\n' > chart_2000.csv
printf 'title,artist\nB\303\251same Mucho,Luis Miguel\n' > chart_2001.csv
cat > chart.tdy.sql <<'SQL'
CREATE TABLE chart (
  title  TEXT NOT NULL,
  artist TEXT NOT NULL
) WITH (files = 'chart_*.csv');
SQL
tdy fit chart.tdy.sql
```

```
  chart_2000.csv           REVIEW    title<-"title"  artist<-"artist"
      note: encoding guessed: this file is not valid UTF-8 and nothing in it names its encoding; it is read as big5, a multi-byte encoding under which bytes that are ASCII can be read as part of another character, chosen from its 1 non-ASCII byte(s) — if text reads wrong, set `encoding` in the sidecar
```

One `¡` is not much to guess from. You know where the files come from, so the
target can say it for all of them:

```sh
cat > chart.tdy.sql <<'SQL'
CREATE TABLE chart (
  title  TEXT NOT NULL,
  artist TEXT NOT NULL
) WITH (files = 'chart_*.csv', encoding = 'windows-1252');
SQL
tdy fit chart.tdy.sql
tdy query "SELECT * FROM dataset('chart.tdy.sql')"
```

```
chart: 2 file(s) match, 2 declared column(s)

  chart_2000.csv           fits      title<-"title"  artist<-"artist"
  chart_2001.csv           fits      title<-"title"  artist<-"artist"
      note: encoding declared: windows-1252; this file is valid UTF-8 (2 non-ASCII byte(s)) and is read as UTF-8, not as windows-1252 — text that is valid UTF-8 states its encoding

2 of 2 file(s) fit `chart`.
wrote chart.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('chart.tdy.sql')"
+--------------+-----------------+
| title        | artist          |
+--------------+-----------------+
| ¡Hey!        | Julieta Venegas |
| Maria Maria  | Santana         |
| Bésame Mucho | Luis Miguel     |
+--------------+-----------------+
```

The declaration replaces the guess, not a fact. A member that is valid UTF-8
with non-ASCII characters, or UTF-16, states its own encoding and keeps it,
with the note above; so a pile that changed from a legacy encoding to UTF-8
one year reads under one declaration. Every other text member is read as
declared, with no guess and no review. A member whose bytes are not text in
the declared encoding is refused, naming where (`encoding = 'utf-8'` therefore
means "never guess": a file that is not valid UTF-8 is refused). The option
says nothing about a workbook or a JSON file. It is enforced against every
member's spec — a sidecar that leaves `encoding` unset or names another
legacy encoding CONTRADICTS — and when the declaration changes or is removed,
tdy's own plans are made again. `tdy draft` never writes it.

### What a file is, and how its dates are written: `format`

tdy takes what a file is from its name, and tries a fixed list of layouts on a
date column. An export can defeat both — one JSON record per line in a file
called `.txt`, stamped the way one API writes time:

```sh
printf '{"id": 1, "created_at": "Tue Aug 01 16:23:56 +0000 2017", "text": "first"}\n{"id": 2, "created_at": "Wed Aug 02 01:00:00 +0200 2017", "text": "second"}\n' > posts.txt
cat > posts.tdy.sql <<'SQL'
CREATE TABLE posts (
  id         BIGINT NOT NULL,
  created_at TIMESTAMP WITH TIME ZONE NOT NULL,
  text       TEXT
) WITH (files = 'posts.txt', timezone = 'UTC', format = 'json');
SQL
tdy fit posts.tdy.sql
```

```
  posts.txt                GAP
      `created_at` (TIMESTAMP WITH TIME ZONE +00:00): reads "created_at", whose values cannot produce that type
          row 1: cannot parse "Tue Aug 01 16:23:56 +0000 2017": timestamp does not match format "%Y-%m-%d %H:%M": input contains invalid characters
          tdy tries a fixed list of date layouts; if these values are written in another, declare it by adding `format = '…'` (strftime, e.g. '%d %B %Y') to the OPTIONS of `created_at`
```

`format = 'json'` on the target has already settled the first half: without it
the file is read as comma-separated text and no column binds. The second half
is a column option:

```sh
cat > posts.tdy.sql <<'SQL'
CREATE TABLE posts (
  id         BIGINT NOT NULL,
  created_at TIMESTAMP WITH TIME ZONE NOT NULL OPTIONS(format = '%a %b %d %H:%M:%S %z %Y'),
  text       TEXT
) WITH (files = 'posts.txt', timezone = 'UTC', format = 'json');
SQL
tdy fit posts.tdy.sql
tdy query "SELECT * FROM dataset('posts.tdy.sql')"
```

```
posts: 1 file(s) match, 3 declared column(s)

  posts.txt                fits      id<-"id"  created_at<-"created_at"  text<-"text"

1 of 1 file(s) fit `posts`.
wrote posts.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('posts.tdy.sql')"
+----+----------------------+--------+
| id | created_at           | text   |
+----+----------------------+--------+
| 1  | 2017-08-01T16:23:56Z | first  |
| 2  | 2017-08-01T23:00:00Z | second |
+----+----------------------+--------+
```

The second record was written at `+0200`; each value's own offset decides its
instant.

On the target, `format` is `'delimited'` (rows of separated fields) or `'json'`
(a document, or one record per line — which of the two is read from the file).
Every member that is not a workbook is read as declared, and one that is not
what the declaration says is refused, never read by its name instead. A
workbook is still known by its name.

On a `DATE` or `TIMESTAMP` column, `format` is a
[strftime](https://docs.rs/chrono/latest/chrono/format/strftime/index.html)
layout, and the option may repeat for a column written several ways. The
declared layouts are the only readings tried for that column — an ISO date
under `format = '%d %B %Y'` is a gap, which names the layout that would read
it — and two that read one value as two dates are settled by `date_order`, as
the built-in ones are. The declaration is checked when the target is read:
refused are a layout that does not read back a date it wrote (`'%Y'`), `%s`
(that is `epoch`), `%Z` (a zone's name, which tdy does not resolve), `%z` on
anything but `TIMESTAMP WITH TIME ZONE`, and `%y` without `year_pivot`.

Both are enforced against every member's spec — a sidecar that reads the file
as the other kind, or the column with a layout the target does not list,
CONTRADICTS — both are part of the lock's fingerprint, and when either is
changed or removed tdy's own plans are made again. `tdy draft` writes neither.

### A column the files do not hold: `from = 'file_name'`

What an export covers is very often only in its name. A column can be
declared as the member's name, or the part of it a `pattern` takes:

```sh
mkdir -p exports
printf 'region;amount\nBern;10.50\nZug;4.00\n' > exports/sales_2023.csv
printf 'region;amount\nBern;11.00\nUri;2.25\n' > exports/sales_2024.csv
cat > sales.tdy.sql <<'SQL'
CREATE TABLE sales (
  year   BIGINT NOT NULL OPTIONS(from = 'file_stem', pattern = '(\d{4})$'),
  region TEXT NOT NULL,
  amount DECIMAL(10,2) NOT NULL
) WITH (files = 'exports/*.csv');
SQL
tdy fit sales.tdy.sql
tdy query "SELECT year, region, amount FROM dataset('sales.tdy.sql')"
```

```
sales: 2 file(s) match, 3 declared column(s)

  exports/sales_2023.csv   fits      year<-the file name  region<-"region"  amount<-"amount"
      note: unit not checked: `amount` has 2 values here; comparing its unit with the pile's takes 5
  exports/sales_2024.csv   fits      year<-the file name  region<-"region"  amount<-"amount"
      note: unit not checked: `amount` has 2 values here; comparing its unit with the pile's takes 5

2 of 2 file(s) fit `sales`.
wrote sales.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('sales.tdy.sql')"
+------+--------+--------+
| year | region | amount |
+------+--------+--------+
| 2023 | Bern   | 10.50  |
| 2023 | Zug    | 4.00   |
| 2024 | Bern   | 11.00  |
| 2024 | Uri    | 2.25   |
+------+--------+--------+
```

`from` is `'file_stem'` (the name without its extension), `'file_name'`, or
`'sheet'` for a workbook read one member per sheet. Without `pattern` the
whole name is the value; with one, its capture group is, or the whole match
when it has no group. The value is read as the column's declared type, so a
date in a name can be a `DATE`.

Nothing is asked: the value is read off the member's own name, as the
reviewed declaration says. What is refused is a member whose name does not
give the value — the pattern does not match, takes nothing, or what it takes
is not the declared type — so one member of twelve cannot join with an empty
year:

```
  exports/sales_latest.csv GAP
      `year` (BIGINT): reads "the file name", whose values cannot produce that type
          the pattern '(\d{4})$' does not match the file name "sales_latest"
```

Also refused is a file that holds a column by the declared name itself, and,
when the target is read, `matches`, `pointer`, `if_missing`, `epoch`,
`na_values` or `whitespace` beside it (each says how a column of the file is
read) and a target whose every column comes from the name. The declaration is
enforced against every member's spec, is part of the lock's fingerprint, and
when it is changed or removed tdy's own plans are made again. `tdy draft`
never writes it. A member planned this way is read whole into memory, as a
workbook is; the streaming reader does not add columns.

### A table printed in sections: `from = 'section_labels'`

A statistical table is often printed once per group, each time under a row
that holds nothing but the group's name. Read as it stands, that row is a
record with no values, and the rows under it do not say whose they are. A
column can be declared as those rows:

```sh
cat > jobs-2020.csv <<'CSV'
Employed persons by industry (thousands);;

Industry;Employed;Unemployed
Men;;
Agriculture;6;1
Mining;15;1

Women;;
Agriculture;4;0
Mining;5;1
CSV
cat > jobs.tdy.sql <<'SQL'
CREATE TABLE jobs (
  sex        TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$'),
  industry   TEXT NOT NULL,
  employed   BIGINT NOT NULL,
  unemployed BIGINT
) WITH (files = 'jobs-*.csv');
SQL
tdy fit jobs.tdy.sql
tdy query "SELECT sex, industry, employed FROM dataset('jobs.tdy.sql')"
```

```
jobs: 1 file(s) match, 4 declared column(s)

  jobs-2020.csv            fits      sex<-the section labels  industry<-"Industry"  employed<-"Employed"  unemployed<-"Unemployed"
      note: skipped 1 leading non-tabular row(s)
      note: `sex`: 2 row(s) holding only `Industry` are read as section labels, as the target declares (from = 'section_labels', pattern = '^(Men|Women)$'), and not as records: "Men", "Women"

1 of 1 file(s) fit `jobs`.
wrote jobs.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('jobs.tdy.sql')"
+-------+-------------+----------+
| sex   | industry    | employed |
+-------+-------------+----------+
| Men   | Agriculture | 6        |
| Men   | Mining      | 15       |
| Women | Agriculture | 4        |
| Women | Mining      | 5        |
+-------+-------------+----------+
```

A label is a row whose first cell is filled and whose other cells are all
empty. It is taken out of the table, and its text is the column's value in
every row down to the next label. With a `pattern`, only a row whose cell
matches is a label, and the value is the pattern's capture group, or the whole
match when it has no group. The value is read as the column's declared type,
so a table printed once per year can give a `BIGINT`.

Nothing in a file marks such a row as a label rather than a record whose
values are missing, so who says which rows are labels decides whether anybody
is asked. A `pattern` says it, in the reviewed declaration, and the member
joins with a note listing the labels it read. Without one, tdy takes every
one-cell row, lists them the same way, and the member waits for `--accept`:

```
  jobs-2020.csv            REVIEW    sex<-the section labels  industry<-"Industry"  employed<-"Employed"  unemployed<-"Unemployed"
      note: skipped 1 leading non-tabular row(s)
      note: `sex`: 2 row(s) holding only `Industry` are read as section labels, as the target declares (from = 'section_labels'), and not as records: "Men", "Women"
      REVIEW: `sex` is read from the rows that hold only `Industry`, taken as labels of the rows under them and removed — nothing in the file marks such a row as a label rather than a record whose values are missing. Accept only if each label is a heading; a `pattern` only the labels match settles it without asking
```

The declaration is for a member that lacks the column. One that holds it
(under its name, or a spelling in `matches` beside `from`) binds it as any
column, so long exports and sectioned ones can share a target. What is
refused:

- **two labels with no record between them** — a year over a sex, sections
  inside sections. One column cannot hold both, and taking the inner one
  would lose the outer in silence;
- **no label at all**, unless the column also declares `if_missing = 'null'`;
- **rows above the first label** under `NOT NULL`: they are in no section. A
  nullable column reads them as NULL, and the note counts them;
- **a label that is not the declared type**, or, under a pattern, a one-cell
  row that does not match it: that row stays a record, and a `NOT NULL`
  column beside it says which row.

One-cell rows after the last record have nothing under them and are no
labels; they are cut as notes under a table are, with a note quoting the
first. Under this declaration a file is one table: it is not split into
several at its blank lines, which here part the sections. A header the
sniffer misses under a title block is looked for as the row that spells every
other declared column.

Also refused, when the target is read: the option on two columns, and
`pointer` or a second `from` beside it. The declaration is enforced against
every member's spec, is part of the lock's fingerprint, and when it is changed
or removed tdy's own plans are made again. `tdy draft` never writes it. A
member planned this way is read whole into memory, as a workbook is. A header
in several rows over such a table is declared too (`header_rows`, next).

### A header in several rows: `header_rows`

A statistics office prints the year once, in a cell merged over that year's
quarters, and the quarters in the row under it. Read with one header row,
either the year row is a title that is skipped, and two years side by side
are two columns both called `Q1`, or the quarter row is a record. Nothing in a
file says how many of its leading rows are header: one row of names over a row
of values and two rows of header look the same. So the target says it.

```sh
cat > sales-2021-22.csv <<'CSV'
Sales by region and quarter (thousands);;;;;;
;2021;;;2022;;
Region;Q1;Q2;Total;Q1;Q2;Total
Bern;18;19;37;20;21;41
Vaud;28;29;57;30;31;61
CSV
cat > sales.tdy.sql <<'SQL'
CREATE TABLE sales (
  region  TEXT   NOT NULL OPTIONS(matches = 'Region'),
  year    BIGINT NOT NULL OPTIONS(from = 'header', row = '1'),
  quarter TEXT   NOT NULL OPTIONS(from = 'header', row = '2', keys = 'Q1, Q2, Q3, Q4'),
  amount  BIGINT NOT NULL OPTIONS(from = 'cells')
) WITH (files = 'sales-*.csv', header_rows = '2');
SQL
tdy fit sales.tdy.sql
tdy query "SELECT region, year, quarter, amount FROM dataset('sales.tdy.sql') WHERE region = 'Bern' ORDER BY year, quarter"
```

```
sales: 1 file(s) match, 4 declared column(s)

  sales-2021-22.csv        fits      region<-"Region"  year<-header row 1 of 4 columns  quarter<-header row 2 of 4 columns  amount<-the cells of 4 columns
      note: skipped 1 leading row(s) before the header
      note: not unpivoted, and in no declared column: "2021 Total", "2022 Total" — a column is unpivoted when, in its header, row 1 reads as `year` (BIGINT) and row 2 is among `quarter`'s `keys`

1 of 1 file(s) fit `sales`.
wrote sales.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('sales.tdy.sql')"
+--------+------+---------+--------+
| region | year | quarter | amount |
+--------+------+---------+--------+
| Bern   | 2021 | Q1      | 18     |
| Bern   | 2021 | Q2      | 19     |
| Bern   | 2022 | Q1      | 20     |
| Bern   | 2022 | Q2      | 21     |
+--------+------+---------+--------+
```

`header_rows = 'N'` says the header of every delimited or workbook member is
`N` rows (2 to 8). They are read as a sidecar's `promote_header` reads them:
in every row but the last, an empty cell takes the cell to its left (the
merged `2021`), and each column is named by its filled cells joined with a
space. That name is what `matches` spells: `Region`, `2021 Q1`,
`Revenue net`. The rows are looked for among the file's first 64, as the rows
whose joined names spell the declared columns the file holds, so a title block
above them needs no word. Exactly one such place stands; two are refused,
naming them.

It is a statement about every member, not a fallback. A member with one header
row is refused, and the refusal says so:

```
  sales-2023.csv           ERROR
        the target declares header_rows = '2', and no 2 consecutive rows among this file's first 64 read as that header: joined top to bottom, the cells of each column must spell the declared columns the file holds
          Row 1 alone spells them: this member's header is one row. It is not this dataset's layout; exclude it, or give it a target of its own.
```

A JSON member has no header rows, and the option says nothing about it.

**A key per header row.** Under `header_rows`, several columns may be
`from = 'header'`, each with the `row` it reads, counted from 1 at the top.
The planner writes an `unpivot` that reads each key from its own row of the
header. It never splits the joined name: an empty cell leaves no trace in a
joined name, and a space may be part of a cell.

- **Which columns are unpivoted**: those no declared column claims, where
  every row that can say so agrees. A typed row says so (its cell reads as a
  year, or it does not), and so does one that lists its `keys`. A `TEXT` row
  that lists nothing takes whatever its cells hold over those columns, so at
  least one row has to be typed or listed, or the target is refused.
- **An empty cell** in such a `TEXT` row is a NULL where the column is
  nullable — a total merged down two rows has no cell in the lower one — and
  refuses the member, naming the column, where it is `NOT NULL`.
- **No key twice**: two columns with the same cells in every declared row are
  refused. `2021 | Q1` and `2022 | Q1` are two keys; under a target that
  declares only the quarter's row they are one, and the refusal names the
  option that tells them apart.
- A row nobody declares is not a column. `from = 'header'` without `row` is
  still the whole cell: the joined name, `2021 Q1`.

A column left out is listed in a note, as above. `Total` sits under a year
too; it is no quarter, so it is not a row of the result.

`header_rows` is enforced against every member's spec (a sidecar that promotes
another number of rows is refused). Both options are part of the lock's
fingerprint, and when one is changed or removed tdy's own plans are made
again. A sidecar a
person writes with an `unpivot` by header row waits for `--accept` even under
the declaration: which header cells it takes is not in its column names, and
only a plan, which reads the file, checks them. `tdy draft` writes neither
option. A member planned with a key per row is read whole into memory. Not
read: a pile whose members differ in header height (declare one target per
height), and a header repeated above each of several tables with no blank row
between them.

### Several tables on one sheet: `ranges`

Tables stacked in a file are told apart at the blank rows between them. Two
tables side by side share their rows, and a table of percentages under the
same header looks like more of the same. Where the tables are is something you
see when you open the sheet, so the target says it. The example workbook has
sales by office at `B3:D5` and again at `F3:H5`, above percentages at `B8:D10`
(run this from the cloned repo):

```sh
mkdir -p ~/offices && cp testdata/ranges/offices-2022.xlsx ~/offices && cd ~/offices
cat > offices.tdy.sql <<'SQL'
CREATE TABLE offices (
  region TEXT   NOT NULL OPTIONS(matches = 'Region'),
  year   BIGINT NOT NULL OPTIONS(from = 'header'),
  amount BIGINT NOT NULL OPTIONS(from = 'cells')
) WITH (files = 'offices-*.xlsx', ranges = 'B3:D5, F3:H5');
SQL
tdy fit offices.tdy.sql
tdy query "SELECT * FROM dataset('offices.tdy.sql') WHERE year = 2022 ORDER BY amount"
```

```
offices: 2 member(s) match, 3 declared column(s)

  offices-2022.xlsx#1      fits      region<-"Region"  year<-the header of 2 columns  amount<-the cells of 2 columns
      note: outside the declared ranges, these rows of sheet "Data" hold two or more cells and are not read: 8–10
      note: declared range B3:D5 of sheet "Data" is read, as the target declares (ranges)
      note: unit not checked: `amount` has 4 values here; comparing its unit with the pile's takes 5
      note: unit not checked: `year` has 4 values here; comparing its unit with the pile's takes 5
  offices-2022.xlsx#2      fits      region<-"Region"  year<-the header of 2 columns  amount<-the cells of 2 columns
      note: declared range F3:H5 of sheet "Data" is read, as the target declares (ranges)
      note: unit not checked: `amount` has 4 values here; comparing its unit with the pile's takes 5
      note: unit not checked: `year` has 4 values here; comparing its unit with the pile's takes 5

2 of 2 member(s) fit `offices`.
wrote offices.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('offices.tdy.sql')"
+--------+------+--------+
| region | year | amount |
+--------+------+--------+
| Bern   | 2022 | 2      |
| Vaud   | 2022 | 4      |
| Genf   | 2022 | 6      |
| Jura   | 2022 | 8      |
+--------+------+--------+
```

Each range is a table of its own: its header and the rows under it, a member
named by its place in the list (`offices-2022.xlsx#2`), with its own plan. One
range leaves the file a plain member. Nothing outside the ranges is read, no
split at blank rows runs, and no review is asked for the choice of cells. The
same ranges are read in every workbook the target matches; a workbook with
several sheets needs `sheet` beside them. A member that is not a workbook is
read as if the option were not there.

Under `header_rows` the header is the first rows of the range. A column with
no cell over it is `col_1`, `col_2`, … counted from the range's first column,
and `matches = 'col_1'` binds it.

**A table grows and a range does not.** Next year's file has one row more, and
the range now ends inside the table. So the row directly above and below a
range and the column on either side are looked at. Two filled cells or more
there and the member waits for `--accept`:

```
  grown-2025.xlsx#1        REVIEW    region<-"Region"  year<-the header of 2 columns  amount<-the cells of 2 columns
      REVIEW: beside declared range B3:D5: row 6, directly below, holds 3 filled cell(s) that are not read — accept only if they are not part of this table (one that has grown needs a longer range)
```

One filled cell, a title or a footnote, is a note. The first member of each
sheet also lists the other rows that hold two or more cells, so a further
table added to the sheet is named, though not read.

Refused when the target is read: two ranges that share a cell, a range of one
row, and one whose rows are all header. Refused when a workbook is fitted: a
range with nothing in it. The option is enforced against every member's spec
(a sidecar that reads other cells, or another member's, is refused), is part
of the lock's fingerprint, and when it is changed or removed tdy's own plans
are made again. `tdy draft` never writes it.

### Where plans live: `plans = 'lock'`

By default every member's plan is its own sidecar, `<file>.tdy.toml`, beside it.
For a dozen monthly exports that is the right place: each one is a file you can
read, diff and hand-edit. For a pile of thousands of small files that share one
plan it is the wrong one. The 7,443 one-record JSON documents in villagerdb's
`items/` fit one drafted target of 121 columns, and as sidecars that is 7,443
copies of one plan — 348 MB of TOML, parsed again on every query.

`plans = 'lock'` keeps each distinct plan once, in the lock, and nothing else
changes: every member is planned, proved and dry-run exactly as before, and the
same files give the same answer.

```
$ tdy fit sales_ok.tdy.sql
sales_ok: 9 file(s) match, 3 declared column(s)

  2025-01.csv              fits      month<-"Datum"  region<-"Region"  amount<-"Betrag"
  …
  2025-10.xlsx             fits      month<-"Date"  region<-"Region"  amount<-"Amount"
  2025-12.csv              fits      month<-"Datum"  region<-"Region"  amount<-"Betrag"

9 of 9 file(s) fit `sales_ok`.
plans: 9 member(s) share 3 plan(s), held in the lock
wrote sales_ok.tdy.lock
```

No sidecar is written. The lock becomes `lock_version = 2`: a `[[spec]]` entry
per distinct plan, laid out exactly as a sidecar's `[spec]` table and keyed by
the blake3 of its canonical form (notes aside), and each member naming the one
it reads:

```toml
[[spec]]
id = "b3:58337d0edfc91805a23fbb94e0cfc706e73a0948c11a85fe87165ea9caceffb6"
method = "heuristic"
tool_version = "0.6.0"
notes = [
    '`month` <- "Datum"',
    '`region` <- "Region"',
    '`amount` <- "Betrag"',
]

[spec.extraction]
format = "delimited"
…

[[member]]
path = "2025-01.csv"
blake3 = "ce0e328449c9c25940b9cc3f479222607cecb099df0c11688bbea69342e18efc"
bytes = 119
spec = "b3:58337d0edfc91805a23fbb94e0cfc706e73a0948c11a85fe87165ea9caceffb6"
plan_check = "b3:3acf74cc24d61fa41f0c73dae450572a815b2cf08cb2389a767b31cb220a4340"
```

`plan_check` binds the plan to that member and those bytes (a hash of the id,
the path, sheet, region and the file's blake3): a `spec =` line pointed at a
sibling's plan is refused by name, where it would otherwise read one file with
another's frame. A refit takes each plan from the lock and re-proves it against the target once
per plan; `dataset()` parses, validates and proves each plan once and reads every
member through one shared copy. On villagerdb, the same build and machine, two
runs each, `plans = 'sidecars'` against `plans = 'lock'`:

| | sidecars | lock |
|---|---|---|
| `SELECT count(*) FROM dataset(…)` | 23.7–24.0 s, 1.15 GB | 5.2–5.4 s, 78 MB |
| refit | 25.7–25.8 s, 1.44 GB | 6.0–6.1 s, 421 MB |
| console `.ls` | 16.8–17.4 s | 0.56 s |
| first fit | 95–114 s, 1.30 GB | 58.8–59.1 s, 407 MB |
| on disk | 348 MB of sidecars + a 1.6 MB lock | a 2.8 MB lock |

Every count and sum came out the same under both, and equal to a Python pass
over the files.

What stays the same:

- **A sidecar still wins.** A member that has one reads it, and its lock entry
  names no plan. Writing a sidecar with `method = "manual"` is how one member
  gets a plan of its own; it is proved like any other and never overwritten.
- **Switching deletes nothing.** Tool-written sidecars left from before the
  declaration are reused as they always were. `tdy fit TARGET --prune-sidecars`
  plans each such member afresh and moves it into the lock only when the plan is
  identical, after the lock is written. Planning afresh is a real plan: a member
  whose frame a model proposed may consult the model again (and cost what that
  costs).

  ```
  plans: 9 member(s) share 3 plan(s), held in the lock
  --prune-sidecars: 9 moved into the lock and removed, 0 kept (hand-written), 0 kept (differs from the plan this fit proved)
  ```
- **Drift, review and acceptance mean what they meant.** A changed file is drift
  and its member alone is re-planned; an acceptance of a lock-held plan is tied
  to that plan's id, so a sidecar written over it asks again. A lock is derived
  state: a plan edited in it no longer hashes to its id, and `dataset()` refuses
  it by name.
- **The other doors know.** `tdy check T --against FILE`, `tdy validate`,
  `tdy profile`, `.accept`, `.ls` and the workbench all read a lock-held plan:

  ```
  $ tdy check sales_ok.tdy.sql --against 2025-01.csv
  sales_ok.tdy.sql: `sales_ok`, 3 column(s)

  2025-01.csv: CONFORMS — plan held in sales_ok.tdy.lock (spec b3:58337d0edfc9…)

  1 of 1 file(s) conform to `sales_ok`.

  $ tdy validate 2025-01.csv
  2025-01.csv: ok
    note: no sidecar — its plan is held in the lock of sales_ok.tdy.sql (spec b3:58337d0edfc9…)
    note: `month` <- "Datum"
    note: `region` <- "Region"
    note: `amount` <- "Betrag"
  ```

`tdy draft` writes `plans = 'lock'` for a pile of 200 files or more, and `tdy
fit` on a sidecar target that has just written 200 sidecars of one plan says so
once on stderr. tdy 0.3.x cannot read a `lock_version = 2` lock: it fails on
the first field it does not know ("… is not a valid lock file: TOML parse error
… unknown field `spec`"), or on the target first ("unknown WITH option
`plans`"). `messy('file')` is a question about a file, not a member, and is
untouched.

### When a file needs a human

Some things no proof can settle. `2025-07.csv` holds integer cents: it parses,
it type-checks, and reading it as whole units is wrong by a factor of a hundred
with the error invisible in any single row. Nothing declares that column, so the
planner refuses it — and you write its spec by hand, in its sidecar, where all
the other structural cleaning lives:

```toml
[[spec.columns]]
name   = "amount"
source = "Betrag Rp."
[spec.columns.parse]
decimal_shift = -2          # exact: 123450 -> 1234.50, no float involved
```

`decimal_shift` moves the decimal point on the digit string, so nothing is
rounded and no float is introduced — which matters, because the only reason it
exists is money. A hand-written spec is marked `method = "manual"` and the
planner will not overwrite it, but it is proved exactly as a planned one is:
conformance, then a dry run.

And then it still does not run:

```
2025-07.csv              REVIEW    (hand-written spec)  month<-"Datum"  region<-"Region"  amount<-"Betrag Rp."
    REVIEW: `amount` applies decimal_shift = -2, which changes every value in the column (a factor of 10^-2)
    tdy does not accept a value-changing step on its own judgement.
    Accept:  tdy fit exports/sales.tdy.sql --accept 2025-07.csv
```

That is the sharpest line in the design. Everything the planner does is
mechanically checked, and none of it can establish that a column of integers is
*units* rather than *cents* — so a person says so, once, and the acceptance is
recorded against that file's bytes and that declaration.

The pile can raise the same question on its own. With three members or more,
`tdy fit` compares each member's typical value per numeric column (the median
of a bounded read) with the pile's, and a member ten times above or below
waits on a person too — `` `amount`: this member's typical value (median
130000) is 100× the pile's (median 1150) — a different unit? `` — accepted the
same way, by name. A busy month is not ten times a normal one; a month in cents
is a hundred. The check needs five values in a member and three members to
compare: a member it cannot judge says so (`` unit not checked: `amount` has 4
values here; comparing its unit with the pile's takes 5 ``) and joins, so a
month in cents among four-row files is named rather than unremarked. Re-fitting an untouched
dataset does not ask again; editing the file expires the acceptance, because it
was about those bytes.

And when you *don't* yet know the data well enough to declare it, the
declaration doesn't have to start from a blank page:

```bash
tdy draft exports/*.csv exports/*.xlsx > sales.tdy.sql
```

sniffs the pile and prints a CREATE TABLE covering what it measured — every
column name in every spelling seen (as `matches`), merged types, and which
files carry which columns. It is a scaffold, not an answer, and its header
comment lists exactly the judgements left to you: which names are synonyms,
which columns should be NOT NULL, whether an absence is a mistake or a fact.
Nothing in the draft is trusted — you edit it, and `tdy fit` proves it like
any other declaration.

A file with several possible *frames* — a JSON document holding several
arrays of records (the single most common "unsure" in real data), a workbook
holding a cover page, a legend and a data sheet — needs no model and no human
once a table is declared: `tdy fit` frames every candidate (each sheet gets
its own framing — its own title rows, its own footer) and tries the
declaration against each. If exactly one fits, the frame is **proved by
elimination** and the note says so; if none fit, you get the ordinary gap
report. If several fit, the answer depends on what was asked: `tdy fit` on
the one file refuses, naming each candidate, because "the spec for this
file" has no single answer; a workbook in a *dataset* becomes one member per
fitting sheet, as described above; and a JSON document with several fitting
record arrays is refused either way, since a record array has no name of its
own to become a member by.

**A document is a record.** A JSON file that holds one object — an item, a
villager, a settings dump — is one row, and a directory of them is the table.
For a root object, the document itself is one more frame beside its arrays,
and it is tried first: an item that happens to carry a one-element
`buyPrices` array is read as the item, by elimination, not as a one-row table
of buy prices. A declared column reaches inside a nested value with
`pointer`, an RFC 6901 pointer into the value of the key it binds:

```sh
mkdir items && cd items
printf '{"id":"acorn","name":"Acorn","games":{"nh":{"sellPrice":{"value":200}}}}' > acorn.json
printf '{"id":"cap","name":"1-up Cap","games":{"nl":{"sellPrice":{"value":80},"buyPrices":[{"value":320}]}}}' > cap.json
printf '{"name":"Lamp","id":"lamp","games":{"nh":{"sellPrice":{"value":1200}}}}' > lamp.json
cat > items.tdy.sql <<'SQL'
CREATE TABLE items (
  id      TEXT   NOT NULL,
  name    TEXT   NOT NULL,
  nh_sell BIGINT OPTIONS(matches = 'games', pointer = '/nh/sellPrice/value'),
  nl_sell BIGINT OPTIONS(matches = 'games', pointer = '/nl/sellPrice/value')
) WITH (files = '*.json');
SQL
tdy fit items.tdy.sql
tdy query "SELECT * FROM dataset('items.tdy.sql')"
```

```
items: 3 file(s) match, 4 declared column(s)

  acorn.json               fits      id<-"id"  name<-"name"  nh_sell<-"games"/nh/sellPrice/value  nl_sell<-"games"/nl/sellPrice/value
  cap.json                 fits      id<-"id"  name<-"name"  nh_sell<-"games"/nh/sellPrice/value  nl_sell<-"games"/nl/sellPrice/value
  lamp.json                fits      id<-"id"  name<-"name"  nh_sell<-"games"/nh/sellPrice/value  nl_sell<-"games"/nl/sellPrice/value

3 of 3 file(s) fit `items`.
wrote items.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('items.tdy.sql')"
+-------+----------+---------+---------+
| id    | name     | nh_sell | nl_sell |
+-------+----------+---------+---------+
| acorn | Acorn    | 200     |         |
| cap   | 1-up Cap |         | 80      |
| lamp  | Lamp     | 1200    |         |
+-------+----------+---------+---------+
```

`matches` (or the column's own name) binds the top-level key as for any
column; the pointer then follows the sidecar's existing rules: one that finds
nothing is a null — so a NOT NULL column refuses the member, naming the row —
one that lands on an object or an array is an error, and there is no wildcard
and no fan-out. It must start with `/`, may be said once, is refused on a
member not read as JSON, and is part of the lock's fingerprint. A declared
pointer is enforced: a member whose sidecar reads that column through another
pointer, or through none, does not conform. A sidecar may still add a pointer
the target does not declare, as it may an `epoch`. A key one document lacks
altogether is a column that member does not have, so it needs
`if_missing = 'null'` like any other. When a document both is a record and
holds an array that produces the declared table, the fit is refused with both
settings that would choose (`record = true`, `pointer = "/rows"`). `tdy draft`
over such a pile drafts every scalar leaf down to four levels as a column
named from its path, with the `matches` and `pointer` already written, and
counts per file which documents have it — `-- in 3468 of 7443 file(s); null
where absent` when the key above it is in every file, since the pointer then
finds nothing rather than a missing column; an array inside a record is never
descended into. A pile whose documents are all read through the same array is
drafted from that array, as before, with a note; `tdy draft --records` drafts
one row per document instead.

Two shapes are not taken for records. A root object whose only arrays are
empty (`{"status":"ok","count":0,"rows":[]}`) is zero records, so `tdy sniff`
declines it, naming the array and `record = true` as the way to say otherwise
(a pile's target still decides: a declared table that binds the envelope's
own keys reads it as one record — but a record read beside an empty array
waits on `--accept`, since nothing proved the zero-row reading wrong). And a root object whose every value is an
object (`{"ace":{…},"bob":{…}}`) may be a map of records keyed by name: it is
read as one record, at a confidence below the flag line, with a note saying
so.

When the layout cannot be enumerated at all — a log line, a report format no
delimiter sniff can frame — and a backend is configured, `tdy fit` asks the
model for the **frame only**: extraction and structural transforms. Its
columns are discarded exactly as the sniffer's are; binding, types,
conformance, the dry run and the whole-file check are all proved on this
side. What no gate can prove is that the model's frame is the only reading of
the file, so the member is marked for review and `dataset()` refuses it until
`--accept` — and a *proven* ambiguity (two fitting arrays, an ambiguous
separator or date order) is never sent to a model at all: declarations settle
those.

Two neighbouring cases draw the same line from both sides. A column one export
simply *lacks* — November predates `Region` — is declarable in the target:

```sql
region TEXT NULL OPTIONS(matches = 'Region', if_missing = 'null')
```

and the planner null-fills it with a note and **no** review, because the
declaration sits in the reviewed `.tdy.sql` — the planner is executing your
decision, not making one. (`if_missing` is refused on a NOT NULL column, and
`'null'` is the only declarable fallback.) But a constant *value* — "November
is all Ticino" — is data the file never contained, so it lives in the sidecar
as a hand-written transform and gates behind `--accept` like the shift does:

```toml
[[spec.transforms]]
op    = "constant"
name  = "region"
value = "Ticino"
```

A `constant` may only add a column, never shadow one the file already has.

Rounding is declared the same way. A file carrying `1234.567` against
`amount DECIMAL(14,2)` is a gap naming the value, unless the column says so:

```sql
amount DECIMAL(14,2) NOT NULL OPTIONS(round = 'half_away')
```

That is the only mode, and it is part of what the lock fingerprints, so
declaring or retracting it voids the proofs. Without it a fitted member
refuses such a value at execution and at fit time's whole-file verification;
a total is never off by a cent nobody was told about.

A **reading** no value can establish is declared the same way. Whether `45`
is 1945 or 2045, and whether `45000` is a number or the spreadsheet serial for
2023-03-15, are facts about the world, so the planner never tries either on
its own — and a declaration in the target authorises it, with a note and no
review:

```sh
printf 'Name;Geboren;Eintritt\nAnna;01.02.45;45000\nBen;13.03.29;45351\n' > staff.csv
cat > staff.tdy.sql <<'SQL'
CREATE TABLE staff (
  name   TEXT NOT NULL OPTIONS(matches = 'Name'),
  born   DATE NOT NULL OPTIONS(matches = 'Geboren', year_pivot = '30'),
  joined DATE NOT NULL OPTIONS(matches = 'Eintritt', epoch = 'excel_days')
) WITH (files = 'staff.csv', date_order = 'dmy');
SQL
tdy fit staff.tdy.sql
tdy query "SELECT * FROM dataset('staff.tdy.sql')"
```

```
+------+------------+------------+
| name | born       | joined     |
+------+------------+------------+
| Anna | 1945-02-01 | 2023-03-15 |
| Ben  | 2029-03-13 | 2024-02-29 |
+------+------------+------------+
```

`year_pivot = '30'` reads a two-digit year below 30 as 20xx and from 30 on as
19xx (`0`..`100`); `epoch` is `'seconds'`, `'milliseconds'`, `'microseconds'`
(since 1970) or `'excel_days'` (days since 1899-12-30, a serial below 61
refused naming its row), and it is the only reading tried for that column.
Both apply to `DATE` and `TIMESTAMP` only, may be said once, and are part of
the lock's fingerprint. Without `year_pivot`, the same file is a gap that
names it:

```
  staff.csv                GAP
      `born` (DATE): reads "Geboren", whose values cannot produce that type
          row 1: cannot parse "01.02.45": date does not match format "%Y%m%d": input contains invalid characters
          these values carry two-digit years, whose century no value states; declare the window by adding `year_pivot = '…'` to the OPTIONS of `born`
```

The declaration authorises the planner's reading, not any hand-written one:
a sidecar reading `%y` under a column that declares no window, or another
one, still waits for `--accept`.

What a source writes for **"no value"** is declared the same way. A typed
column already reads an empty cell, `NA`, `n/a` and the like as NULL; a
statistics office's `.....` is its own convention, so the planner does not
guess it:

```sh
printf 'Kanton;Alter\nBern;41\nUri;.....\nZug;43\n' > ages.csv
cat > ages.tdy.sql <<'SQL'
CREATE TABLE ages (
  canton TEXT NOT NULL OPTIONS(matches = 'Kanton'),
  age    BIGINT OPTIONS(matches = 'Alter', na_values = '.....')
) WITH (files = 'ages.csv');
SQL
tdy fit ages.tdy.sql
tdy query "SELECT * FROM dataset('ages.tdy.sql')"
```

```
+--------+-----+
| canton | age |
+--------+-----+
| Bern   | 41  |
| Uri    |     |
| Zug    | 43  |
+--------+-----+
```

`na_values` is a comma-separated list, matched against the trimmed cell in any
case. On a `TEXT` column, which reads no missing-value vocabulary of its own,
the listed cells are the only ones nulled; under a wide reading it goes on the
`from = 'cells'` column. It is refused on a `NOT NULL` column, enforced
against every member's spec, and part of the lock's fingerprint. Without it,
the file is a gap, and where the cell holds no digit and no letter the gap
names the option:

```
  ages.csv                 GAP
      `age` (BIGINT): reads "Alter", whose values cannot produce that type
          row 2: cannot parse ".....": invalid digit found in string
          "....." holds no digit and no letter; if that is how this source writes "no value", declare it by adding `na_values = '.....'` to the OPTIONS of `age`
```

**Whitespace** is the same kind of statement. Every cell is trimmed before
anything else, and a cell that is then empty is NULL — right for nearly every
export, and wrong for a column whose padding or line breaks are content.
`whitespace = 'keep'` on a `TEXT` column reads its cells exactly as written:

```sh
printf 'drink,measure\nGimlet,"2 oz "\nMojito,\nToddy,"\n"\n' > measures.csv
cat > measures.tdy.sql <<'SQL'
CREATE TABLE measures (
  drink   TEXT NOT NULL,
  measure TEXT OPTIONS(whitespace = 'keep')
) WITH (files = 'measures.csv');
SQL
tdy fit measures.tdy.sql
tdy query "SELECT drink, measure IS NULL AS missing, length(measure) AS len FROM dataset('measures.tdy.sql')"
```

```
+--------+---------+-----+
| drink  | missing | len |
+--------+---------+-----+
| Gimlet | false   | 5   |
| Mojito | true    |     |
| Toddy  | false   | 1   |
+--------+---------+-----+
```

The trailing space of `2 oz ` stays, the cell holding only a line break is a
value of length 1, and the empty cell is still NULL. Without the option the
lengths are 4 and NULL. It is refused on any other type, enforced against
every member's spec in both directions, and part of the lock's fingerprint.
In a sidecar it is `keep_whitespace = true` in the column's `parse`.

A **shape** is declared the same way. Many exports carry one column per year
where the table you want has one row per year. In such a file the name of the
value appears nowhere: the cells are numbers under `2021`, and that they are
revenue is something only you can say. So the target says it, on two columns
together: `from = 'header'` on the column whose values are the header cells,
`from = 'cells'` on the column whose values sit under them.

```sh
printf 'Kanton;2021;2022;Total\nZH;100.00;120.00;220.00\nBE;80.00;;80.00\n' > revenue_2022.csv
printf 'Kanton,Jahr,Umsatz\nGE,2023,50.00\nZH,2023,150.00\n' > revenue_2023.csv
cat > revenue.tdy.sql <<'SQL'
CREATE TABLE revenue (
  canton TEXT          NOT NULL OPTIONS(matches = 'Kanton'),
  year   BIGINT        NOT NULL OPTIONS(matches = 'Jahr', from = 'header'),
  amount DECIMAL(12,2)          OPTIONS(matches = 'Umsatz', from = 'cells')
) WITH (files = 'revenue_*.csv');
SQL
tdy fit revenue.tdy.sql
tdy query "SELECT * FROM dataset('revenue.tdy.sql') ORDER BY year, canton"
```

```
revenue: 2 file(s) match, 3 declared column(s)

  revenue_2022.csv         fits      canton<-"Kanton"  year<-the header of 2 columns  amount<-the cells of 2 columns
      note: not unpivoted, and in no declared column: "Total" — their header cells do not read as `year` (BIGINT)
      note: unit not checked: `amount` has 3 values here; comparing its unit with the pile's takes 5
      note: unit not checked: `year` has 4 values here; comparing its unit with the pile's takes 5
  revenue_2023.csv         fits      canton<-"Kanton"  year<-"Jahr"  amount<-"Umsatz"
      note: unit not checked: `amount` has 2 values here; comparing its unit with the pile's takes 5
      note: unit not checked: `year` has 2 values here; comparing its unit with the pile's takes 5

2 of 2 file(s) fit `revenue`.
wrote revenue.tdy.lock

Query it:  tdy query "SELECT * FROM dataset('revenue.tdy.sql')"
+--------+------+--------+
| canton | year | amount |
+--------+------+--------+
| BE     | 2021 | 80.00  |
| ZH     | 2021 | 100.00 |
| BE     | 2022 |        |
| ZH     | 2022 | 120.00 |
| GE     | 2023 | 50.00  |
| ZH     | 2023 | 150.00 |
+--------+------+--------+
```

The declaration is a fallback: `revenue_2023.csv` has both columns by name
and is read as it always was. For `revenue_2022.csv` the planner writes an
`unpivot` into the sidecar, and what it can check, it checks:

- **Which columns are unpivoted**: the header cells no declared column claims
  that read as the key's type. `Total` does not read as a `BIGINT`, so it is
  left out, and the note under the member says so. For a key that is text,
  where every header cell reads, list them: `OPTIONS(from = 'header', keys =
  'Q1, Q2, Q3, Q4')` — required on a `TEXT` key, optional on any other. A
  listed key is matched as written (`q1` is not `Q1`, and is left out with the
  same note).
- **No key twice**: two header cells that are the same year, or the same date
  spelt two ways, are refused; unpivoted they would be two rows with nothing
  to say which holds the value.
- **Every cell under them** reads as the value column's type, or the gap names
  the column and the row. A blank cell is a row with a NULL, never a dropped
  row; under a `NOT NULL` value column it is refused.
- **At least two** such columns. One is a column under another name.

What it cannot check is that the cells are `amount` and not some other
measure — a costs export in the same layout would fit. The declaration is your
statement that the files this target names hold that measure. Without it the
planner never unpivots, and the gap names the option:

```
  `year` (BIGINT): no column of this file binds
    looked for "year", "Jahr"
    the file has ["Kanton", "2021", "2022", "Total"]
    but 2 header cell(s) read as BIGINT: "2021", "2022"
    If this file is laid out wide — one column per `year` — declare the reading:
      year BIGINT OPTIONS(from = 'header')
      and OPTIONS(from = 'cells') on the column the cells under them hold.
    If one of the file's columns supplies it instead, say so with OPTIONS(matches = '…').
```

As with `epoch`, the declaration authorises the planner's reading and no
other: an `unpivot` in a member's sidecar under a target that does not declare
it for those two columns waits for `--accept`. Under the declaration the header
is also looked for where it is: a row of years below a title block, or cut off
from its table by a blank row, is found when it spells one of your other
columns (`Kanton`) and is the only row that does. The planner takes one shape
step and only this one. A header in two rows (`2024` over `Q1`) is declared
with `header_rows` and a key per row (above); a transposed report and a long
file under a wide target are still a sidecar written by hand.

If any member cannot be fitted, **no lock is written at all**. A dataset that
silently omits the months that did not fit is exactly the failure this is
built to prevent.

Members are read in lock order in a single partition, and the query above
them runs in one partition too, so row order is deterministic and `--frozen`
keeps meaning "same files, same answer": a `WHERE` keeps the order of the
scan, and a sum over floats adds its values in the same order on every run.
The exception is a `UNION ALL` you write yourself, whose branches are read
side by side and arrive in no fixed order. Because
conformance already proved every member has an identical schema, the union is
a concatenation — there is nothing to coerce, and no chance of the silent
Int64-plus-Utf8-becomes-Utf8 widening an ordinary `UNION ALL` would do.

### What a column holds: `tdy profile`

Every judgement left to a person — a `matches` clause, a `date_order`, which
of two columns is the amount — used to be made from the first rows of the
file, and the first rows are exactly where the trouble is not. `tdy profile`
reads the whole file in the frame tdy would read it with (the sidecar's, or
the sniffer's when there is none) and says, per column, what is there:

```bash
$ tdy profile testdata/drifting_exports/2025-08.csv
testdata/drifting_exports/2025-08.csv: 4 rows, the whole table; 4 column(s); frame: sniffed (no sidecar; heuristics only, not saved)
  #  column  non-empty  empty  distinct  min         max         most frequent shape
  1  Datum           4      0         1  31.08.2025  31.08.2025  99.99.9999 (100.0%)
  2  Region          4      0         4  Nord        West        Aa+ (100.0%)
  3  Betrag          4      0         4  1'800.00    1'830.00    9'999.99 (100.0%)
  4  Betrag          4      0         4  1'945.80    1'978.23    9'999.99 (100.0%)
```

That is the member `tdy fit` refused for having two `Betrag` columns, under the
file's own spelling, and the second runs about 8% above the first. Which one
is the amount is still your sentence to write — the profile infers nothing,
writes nothing, and nothing in tdy reads one to change a spec.

A *shape* is the value with every digit a `9` and every letter an `A` or `a`
(runs of one case collapse to `A+`/`a+`, digit runs past eight to `9+`), which
is what makes a format drifting halfway down a column visible.
`testdata/profile_mixed_dates.csv` hides six dotted dates after row 60:

```bash
$ tdy profile testdata/profile_mixed_dates.csv --head 50
testdata/profile_mixed_dates.csv: first 50 rows only (--head) — NOT the whole table; 3 column(s); frame: sniffed (no sidecar; heuristics only, not saved)
  #  column  non-empty  empty  distinct  min         max         most frequent shape
  1  Datum          50      0        50  2025-01-01  2025-02-22  9999-99-99 (100.0%)
  2  Region         50      0         4  Nord        West        Aa+ (100.0%)
  3  Betrag         48      2        48  1'201.50    1'250.50    9'999.99 (100.0%)
$ tdy profile testdata/profile_mixed_dates.csv --column Datum
testdata/profile_mixed_dates.csv: 100 rows, the whole table; 3 column(s); frame: sniffed (no sidecar; heuristics only, not saved)
column `Datum` (position 1): 100 non-empty, 0 empty, 100 distinct
  min  01.03.2025
  max  2025-04-10
top values:
  01.03.2025  1  1.0%
  02.03.2025  1  1.0%
  03.03.2025  1  1.0%
  04.03.2025  1  1.0%
  05.03.2025  1  1.0%
shapes:
  9999-99-99  94   94.0%  2025-01-01
  99.99.9999   6    6.0%  01.03.2025
```

`--column` gives one column's five most frequent values and every shape with
an example (`--column '#4'` names one by position when two share a name);
`--sheet` and `--rows 6-9` profile one sheet or one stacked table (a sheet's rows
are its own row numbers, as Excel shows them), `--range F3:H5` the cells of one
table on a sheet, and `--pointer /q2` one record array
of a JSON document that holds several. Past 10,000
distinct values a column reports a floor and no top five, because an
approximate count is not one anyone could check. Text is read in one streamed
pass, so a 50 MB file profiles in about 12 MB of memory. The same profile is
`.profile` in the console, `p` on a file or a member in the workbench, and the
`profile` tool over MCP.

## For humans: `tdy ui`

```bash
tdy ui                       # or `tdy-tui` — the workbench, rooted here
tdy ui sales.tdy.sql         # or `tdy-tui sales.tdy.sql` — the workbench, fitted
```

There is one mode. `tdy ui` opens the workbench: a file browser on the left
listing everything tdy can read plus any targets, each with a one-glance
status (`✓ 0.95` sniffed, `✗ stale`, and for a target `no lock` / `locked` /
`drift (N)`); a main pane on the right showing whatever you're looking at;
and underneath both, the same console as `tdy console` — a `tdy>` prompt
taking dot-commands (`.sniff`, `.fit`, `.cd`, …) and SQL. Point it at a
`.tdy.sql` target — named on the command line, or the one target found in a
bare `tdy ui`'s directory — and it opens rooted there with the target
already fit: as a **dry run** (`.fit <target> --dry-run`), because looking
must not write a lock or carry over an acceptance. `f` on the pile refits
for real. Anywhere else — no target, several, a directory, or a plain data
file — it opens the same workbench with nothing fit yet (a data file starts
with `.show` of it). A workbook's raw view — File pane or Member pane alike
— shows one sheet as a grid, in the file's own header spelling and values,
not just its shape: the first sheet by default, `[`/`]` in the workbench (or
`.show FILE --sheet NAME` in the console) stepping to another, clamped, not
wrapping. Every keyboard shortcut — `s` to sniff the selected file, `f` to
fit a target, `d`/`D` to mark files and draft over the marks, `t` to edit
the target, Enter on a directory, Backspace to go up — dispatches the
equivalent console line and echoes it into the scrollback exactly as if you
had typed it, so the transcript at the bottom is a complete, literal record
of the session rather than a UI you have to trust separately from it. `[`/`]`
is the one exception: it changes the view, the same way arrow-key movement
previews a browser selection, and leaves no scrollback line behind. `?`
shows the key list for whichever pane has focus. `tdy console` forces the
plain console even when the terminal UI is installed.

Editing closes the loop: `t` opens the target (and `e` a member's sidecar)
in `$EDITOR`, and coming back re-fits the pile as a dry run, in the
scrollback like a typed line; a change made in another window is named in
the status line — "changed on disk — f refits" — rather than acted on.

A member view puts the gap next to the file's own rows, in the file's own
spelling — what a `matches` clause needs — with remedies as numbered one-key
edits. Picking one shows the diff of your declaration *before* writing it;
confirming is the one sanctioned write, followed by a dispatched refit. Esc
or `n` cancels that staged diff without writing anything; `.abort` (or
Ctrl-C on an empty console prompt) discards a buffered SQL statement, in
the workbench and the plain console alike.

The screen that matters is the accept screen, and it walks the same two-step
gate as the console's own `.accept`. A member behind the review gate is
opened from its own inspection view, and `a` there does not accept — it
dispatches `.accept <target> <member>`, which *reads the file* and shows you
the consequence: the raw values beside what they become, and the largest and
smallest results over every row, because a `decimal_shift` applied the wrong
way is invisible in the head of a file and obvious at its ends. Only a second
`a`, which re-dispatches that same line, accepts — one member at a time.
There is no accept-all anywhere.

It is a view over the same artifacts, never a parallel store: a TUI session
leaves behind exactly the sidecars, target and lock a CLI session would, so
the git diff afterwards reads like any other. It ships as its own binary so
that ratatui stays out of `tdy`'s dependency tree:

```bash
cargo install --path tdy-tui   # from a source checkout, beside `cargo install --path .`
```

## For AI agents: `tdy mcp`

```bash
tdy mcp --root ./exports          # stdio MCP server, confined to ./exports
```

The same surface — `sniff`, `profile`, `draft`, `fit`, `check`, `query`,
`validate` — as MCP tools with structured results, for agents that do data work. The pitch is
the one this whole tool makes, sharpened: an agent gets parsing where a wrong
value is structurally prevented, and failure comes back as an object it can
act on rather than prose to re-parse.

Two properties are deliberate:

- **Every path is confined to `--root`** — tool arguments, the file
  references inside SQL, the members a target's globs resolve to, and the
  paths a lock records. Checked on canonicalised paths (so `../` and
  symlinks do not escape), and enforced where each file is *opened*, not
  only where the request is parsed.
- **The review gate survives the agent.** By default the agent can *see*
  every review reason, structured, but cannot accept one: acceptance is a
  human judgement, and the refusal tells the agent to relay the question to
  its user. Starting the server with `--allow-accept` is the operator's
  explicit statement that this agent may take those judgements.

What the agent can see is exactly everything under `--root`: the `query`
tool runs arbitrary (read-only) SQL, and "confined to the root" means it can
read any file there, not only the ones you had in mind. Point `--root` at
the data directory, not at a project tree that also holds credentials or
anything else the agent has no business reading.

Query results are row-capped (default 200, max 10,000) with the truncation
declared, so a curious agent gets a preview and a `row_count`, not a flood.

## The spec language (sidecar body)

```toml
[spec.extraction]
format = "excel"            # delimited | excel | fixed_width | lines | json
sheet_name = "Umsatz"

[[spec.transforms]]         # applied in order, on raw strings
op = "skip_rows"            # skip_rows | transpose | promote_header
head = 3                    # | drop_rows_matching | remove_empty | fill_down
tail = 1                    # | split_column | section_labels | unpivot
                            # | source_name | constant

[[spec.transforms]]
op = "promote_header"
rows = 2                    # two-row header: the upper rows fill right, then
                            # the rows are joined with " "

[[spec.transforms]]
op = "fill_down"
columns = ["Region"]        # vertically merged cells

[[spec.transforms]]
op = "unpivot"
id_columns = ["Region", "Produkt"]
value_columns = ["2025 Jan", "2025 Feb", "2025 Mär", "2025 Dez"]
variable_name = "month_raw"
value_name = "revenue_raw"

[[spec.columns]]            # a projection: unlisted columns are dropped
name = "month"              # you name what you want; the file stays what it is
source = "month_raw"
dtype = { type = "date", format = "%Y %b" }
parse = { replace = [{ from = "Mär", to = "Mar" }, { from = "Dez", to = "Dec" }] }

[[spec.columns]]
name = "revenue"
source = "revenue_raw"
dtype = { type = "decimal", precision = 12, scale = 2 }
parse = { thousands_separator = "'", strip = "^CHF\\s*", na_values = ["n/a"] }

[[spec.columns]]            # a ledger column: "(CHF 1'234.50)" is -1234.50
name = "balance"
dtype = { type = "decimal", precision = 12, scale = 2 }
parse = { thousands_separator = "'", strip = "CHF\\s*", negative = "parentheses" }
```

Spreadsheets: `.xlsx`, `.xlsm`, `.xls` (BIFF8) and `.ods` all go through
`format = "excel"` and are covered by fixtures that assert the same table
reads identically in every container. `.xlsb` is routed too and calamine
reads it, but there is no pure-Python writer for it, so it has no generated
fixture and is the one spreadsheet path this suite does not check.

Types: `utf8 | bool | int64 | float64 | decimal(p,s) | date | timestamp` —
mapping 1:1 onto Arrow. Typing happens *last*, so transforms never reason
about types and every cast failure points at an exact row.

Details worth knowing:

- **`promote_header` fills right only on the rows above the last one.** A
  horizontally merged title ("2025" spanning four month columns) leaves
  blanks to its right, and those inherit. A blank in the *final* header row
  does **not** inherit from its left neighbour — that would label one column
  with another column's meaning. It takes whatever the upper header rows
  contribute at that position, and becomes `col_N` only if they are blank
  too.
- **`fixed_width` offsets are character positions**, not bytes: the columns
  you would count in a monospace editor. Byte offsets shift by one for every
  non-ASCII character earlier in the line, sliding every later field into its
  neighbour.
- **`timestamp.timezone` converts, it does not relabel.** An Arrow timestamp
  with a timezone is a UTC instant, so `10:00` declared `+02:00` is stored as
  08:00 UTC. Only fixed offsets are accepted (`UTC`, `+02:00`, `-0500`); a
  named zone like `Europe/Zurich` is rejected rather than guessed, because
  daylight saving cannot be resolved from the value alone. If the format
  itself parses an offset (`%z`), that offset wins.
- **`negative` says how a negative number is written** when it is not written
  with a leading `-`: `parentheses` for the accounting `(1,234.50)`, or
  `trailing_minus` for the mainframe `1234.50-`. It is never inferred — the
  sniffer notices the shape, keeps the column as text and says which
  declaration would type it — because `(5)` is a footnote marker at least as
  often as it is minus five. Declaring it is the *only* correct repair:
  `strip`-ing the bracket away deletes the sign and reads the value as
  positive, so a `strip` that would do that on a numeric column is refused at
  execution, naming the row and the remedy.
- **`decimal` and a value with more fractional digits than `scale`:** a
  sniffed sidecar rounds half away from zero and says so in `notes`, because
  rows it never read may be rounded. A sidecar `tdy fit` writes carries
  `round = "error"` unless the target column declares
  `OPTIONS(round = 'half_away')`, so such a value is refused naming the row —
  at execution, and by the whole-file verification at fit time, so a value the
  probe never saw cannot round silently. Rounding is a value change; the
  declaration is what authorises it.
- **`format = "json"` with `record = true`** reads the object at `pointer`
  (the document's root when absent) as ONE row: its keys, in the document's
  own order, are the header, and a nested value is a cell of compact JSON text
  as it is inside a records array. An array, a scalar or a null there is an
  error naming what was found, and `record = true` with `lines = true` is
  refused. It is never implied: a sidecar without it whose pointer lands on an
  object keeps the error it always had. `tdy sniff` writes it for a root
  object with no array in it; one that holds arrays is still read as the
  ranked array, with a note naming the record reading.
- **A column may declare a JSON `pointer`** (RFC 6901) into its source value,
  so a nested `{"addr": {"city": …}}` becomes a text column instead of a
  string of JSON. Any depth, and the same source may be opened more than once.
  An unresolvable pointer is a null; one landing on an object or array is an
  error, since the column would go back to holding JSON.
- **A JSON number keeps its value, and its written digits wherever a double
  could not hold them.** One a double holds exactly reads as it always has
  (`1e3` is `1000.0`); one it does not — an identifier past 64 bits, a
  thirty-digit amount — reads as the file wrote it, never as its nearest
  double, so it can land in `TEXT` or `DECIMAL(p, s)`; and `0.00000123` stays
  `0.00000123`, not `1.23e-6`.
- **`epoch = "seconds" | "milliseconds" | "microseconds"`** reads an integer
  timestamp. Seconds also work with `format = "%s"` alone, which is what
  chrono's specifier already means; the option exists for the scales it does
  not spell. It requires `format = "%s"` beside it, so the two cannot
  disagree about how to read one value. **`epoch = "excel_days"`** reads a
  spreadsheet serial — `45000` is 2023-03-15 — whole days on a `date` column
  and a fraction for the time of day on a `timestamp` one, from the digits,
  never through a float, rounded to the millisecond (a spreadsheet writes
  ~15 significant digits, so 08:00 arrives as `45000.3333333333`); a serial
  below 61 or past 2958465 (9999-12-31) is refused naming its row (Excel
  counts a 29 February 1900 that never was), and a time of day on a `date` is
  refused rather than dropped. A target declares it per column with
  `OPTIONS(epoch = '…')`. In a pile, any `epoch` in a member's sidecar is a
  judgement — that a column of integers is time at all — so the member waits
  for `--accept` unless its target column declares that same unit (a sidecar
  that joined silently before this now asks once — `format = "%s"` alone
  counts as `epoch = "seconds"`, which is what it reads); and where the target does
  declare one, a sidecar reading the column any other way is refused.
- **`year_pivot` decides the century of a two-digit year.** Under `%y`, a
  year below the pivot is 20xx and one at or above it 19xx:
  `parse = { year_pivot = 30 }` on `dtype = { type = "date", format =
  "%d.%m.%y" }` reads `01.02.29` as 2029-02-01 and `01.02.45` as 1945-02-01.
  Unset keeps chrono's window (1970–2069), which reads that `45` as 2045 — a
  birth year a century late. Only on a `date` or `timestamp` read with `%y`,
  and never inferred: the file does not say which century it means. A target
  declares it per column with `OPTIONS(year_pivot = '…')`, which is what lets
  `tdy fit` read two-digit years at all.
- **`source_name` turns where a file *is* into a column.** The period a
  monthly export covers is very often only in its filename. `from` picks
  `file_stem`, `file_name`, `sheet` or `path`, and an optional `pattern`'s
  first capture group narrows it (`(\\d{4})` on `sales_2025.xlsx` gives
  `2025`). A pattern that does not match is an error, not an empty column —
  a silently empty `year` on one member of twelve is the gap it exists to
  prevent. It may only add, never shadow, and it carries no review gate,
  because the value is *derived* from the path rather than told to tdy.
  A target declares it per column with `OPTIONS(from = 'file_stem', pattern =
  '…')`, and `tdy fit` then writes it.
- **`section_labels` turns label rows into a column.** A table printed once
  per group, each under a row holding only the group's name:
  `{ op = "section_labels", column = "Industry", into = "sex" }` removes every
  row whose `column` cell is filled and whose other cells are empty, and adds
  `into`, holding the label of the section a row is in (empty above the first
  label). An optional `pattern` says which such rows are labels, and its
  capture group is the value. It comes after `skip_rows` and `promote_header`,
  once per spec, and before `unpivot`, `source_name` and a valued `constant`.
  Two labels with no record between them, a label with nothing under it at
  the end of the table, and a table with no label are errors naming the rows:
  each is a reading that would otherwise lose or invent a group. It may only
  add, never shadow; it does not stream. Never inferred. In a pile it waits
  for `--accept`, unless the target declares the column with `OPTIONS(from =
  'section_labels', pattern = '…')` — the same pattern — and `tdy fit` then
  writes it.
- **`unpivot` can read the rows of a header (`levels`).** Under
  `promote_header` with `rows = 2` the columns are called `2021 Q1`,
  `2021 Q2`, …, and a plain `unpivot` puts that joined name in its variable
  column. `levels = [{ row = 1, name = "year" }, { row = 2, name = "quarter" }]`
  adds one column per entry, holding that header row's own cell over each
  unpivoted column: the upper rows filled rightward as `promote_header` fills
  them, an empty cell an empty value. The cells are read from the header rows
  themselves, never split out of the joined name. Refused: a row past the
  header's height, a row or a name used twice, a name the output already
  has, and a value column that was not under the promoted header. A spec with
  `levels` is not streamed. A target declares it with `header_rows` and
  `OPTIONS(from = 'header', row = '…')`, and `tdy fit` then writes it.
- **`WITH (provenance = 'true')`** on a target adds `_member` (the lock-relative
  path) and `_row` (1-based within that member) to what `dataset()` returns.
  Opt-in, because a dataset's schema is what the declaration says it is; and
  part of `target_hash`, so turning it on voids proofs taken against the
  narrower shape.
- **`transpose` flips the table**, rows into columns, for a file laid out for
  reading rather than analysis — variables down the left, observations across
  the top. It takes no options and must come before `promote_header`: after
  the flip the values that were the first column are the first *row*, so
  `promote_header` does what it always does. It needs the whole table in
  memory by definition, so it does not stream. The sniffer never applies it —
  the layout it cures and an ordinary wide report that wants `unpivot` look
  identical, and only a person knows which one they have — but it says so in a
  note when it sees the shape.
- **`split_column` replaces one column with several**, by literal delimiter,
  by character position, or by a regex's capture groups. It is total by
  construction: a delimiter split stops after as many parts as `into` names
  and keeps the remainder in the last one, so a value can never make more
  parts than there are columns for it. It can make *fewer* — a value with no
  separator — and that is an error naming the row unless the spec declares
  `on_short = "null"`, which says the tail is optional and fills it with
  nulls while keeping the head.
- **`fill_down` has a `direction`.** `down` (the default) is the merged-cell
  and written-once-at-the-top layout; `up` is the same layout with the label
  written at the *bottom* of its group. Both readings are valid for a file
  with blanks in a category column, which is why the direction is declared and
  never inferred.
- **`remove_empty` drops rows that hold nothing.** A row whose every cell is
  empty after trimming — the `;;;` spacer an export writes between groups —
  is otherwise a record of nulls that `count(*)` counts. It takes no options,
  it drops rows only, and it must come after `skip_rows`, `promote_header` and
  `transpose`, since before them it would change what they count, and before
  `source_name` or a valued `constant`, since after them no row is empty. Its
  order against `fill_down` matters: filling first puts the label into a
  spacer row, which then survives as a record with no amount. Never inferred;
  for an all-empty *column*, the sniffer's note says to leave it out of
  `columns`.
- **`columns` is a projection.** There is no drop or rename op; `source` →
  `name` is the only renaming, and unlisted columns do not appear.

## Design notes

- **Sync/async split**: `TableFunctionImpl::call` runs during SQL planning
  and is synchronous, so LLM inference happens in an async pre-pass over the
  query text that materializes sidecars on disk; the UDTF only ever loads a
  sidecar or falls back to synchronous heuristics. `--frozen` is that split
  turned into a guarantee. The pre-pass *tokenizes* the SQL rather than
  regexing it, so a `messy()` call inside a comment or a string literal is
  not a file reference.
- **Every spec is gated before it is written.** Whether it came from the
  sniffer or the model, a spec is validated *and* dry-run against the real
  file before it reaches a sidecar. A sidecar loaded later is re-validated on
  every load — it is hand-editable, so it is untrusted input — and its
  fingerprint must still match the file, which is what makes re-running the
  dry run unnecessary. `tdy validate` runs it on demand.
- **The sniffer's columns come from the post-transform header.** It builds its
  column list from the header of a table that has already had every transform
  applied, so `source` always resolves and always resolves to the right
  column — including when two columns share a name.
- **Locale fixes are literal**: German month names are handled by explicit
  `replace` pairs in the sidecar, not by locale tables shipped in the
  binary. Dumber and fully auditable.
- **Bounded work**: sampling reads the head and tail of a file, not the file;
  previews and dry runs cap the extraction itself; output is produced in
  64k-row batches.
- **One partition**: a query runs in a single partition, in file order.
  Spreading it over the cores returned a filter's rows in the order the
  threads finished and changed the last digits of a float sum from run to
  run. Parsing is most of a query and was never parallel, so this costs
  little: nothing measurable on filters and aggregates over a 108 MB file,
  about a fifth on a join that produces 120 million rows.
- **Text files stream.** The obvious way to run a spec — read the file into
  `Vec<Vec<String>>`, transform it, then type it — costs about eight bytes of
  memory per byte of source, because a five-character field carries a 24-byte
  `String` header and its own allocation. Delimited files, log lines and
  fixed-width reports instead go row by row into 64k-row Arrow batches, and
  that intermediate never exists:

  | `count(*)` over | materialising | streaming |
  |---|---|---|
  | 140 MB CSV, 3M rows | 3.11 s, 1,676 MB | **2.93 s, 86 MB** |
  | 190 MB nginx log, 2M lines | 3.27 s, 1,376 MB | **2.76 s, 98 MB** |
  | 987 MB CSV, 21M rows | refused: over `max_cells` | **20.9 s, 88 MB** |
  | 134 MB CSV, 1,000 columns | refused | **6.4 s, 114 MB** |
  | 138 MB NDJSON, 1.5M records | 2.9 s, 2,128 MB | **2.9 s, 78 MB** |

  Memory does not move with the file, in either dimension: a 987 MB CSV is
  read in 88 MB, the same as a 140 MB one, and a thousand-column file in 114
  MB. Nothing proportional to the source is ever held — not the rows, not the
  decoded text, and a batch is bounded by cells rather than rows, since a row
  is as wide as the file.

  Faster as well as smaller: not allocating tens of millions of strings more
  than pays for the extra passes. (A log needs no counting pass at all — its
  columns are named by the pattern's capture groups, so there is no width to
  discover — unless a `skip_rows` tail makes the row count matter.)

  A file whose sidecar names a non-UTF-8 encoding is still decoded whole,
  because choosing an encoding correctly needs the whole file: one of the test
  fixtures is ASCII for 12 KB and then is not, so a guess made from a sample
  is never frozen. When the sidecar is written, tdy checks incrementally
  whether the file is valid UTF-8 throughout — in a fixed buffer — and leaves
  `encoding` unset if it is, so the file streams. If it is not, the encoding
  is guessed from the whole file, written into the sidecar, and named in a
  note; a multi-byte guess (Shift_JIS, GBK, …), under which a wrong guess can
  swallow ASCII characters, lowers the confidence to 0.50 and makes a pile
  member wait for `--accept`. (`--quick` reads no further than the sample and
  leaves an ASCII sample's encoding unset, to be decided at each query.)

  Above 64 MB a streamable file also stops being loaded into a table at all:
  `messy()` returns a lazy provider that re-reads the file on each scan and
  hands DataFusion one batch at a time over a bounded channel, so no batch
  outlives the operator consuming it. Below that threshold the file is parsed
  once and cached instead, which is the better trade when a query names the
  same file twice. `TDY_LAZY_ABOVE_BYTES` moves the line.

  NDJSON streams too, though its header — the union of every record's keys —
  has to be discovered by a pass over the file first, since a key that appears
  only in the last record still has to become a column. Excel and a JSON
  *array* do not stream: each is one document, and no record exists until it
  has been parsed whole. Neither does a spec with `transpose`, `split_column`,
  `section_labels`, `source_name`, `constant`, an `unpivot` with `levels` or an
  upward `fill_down`, nor one with an unusual transform order — those fall back to
  the materialising path, so no spec is ever *refused* for being unusual. The
  two executors are held to producing identical batches over every text
  fixture in the tree, and `TDY_NO_STREAM=1` forces the old path if you want
  to check that on a file of your own.

### Limits

`[limits]` in the config caps what a single run will attempt, so a
pathological file fails with a sentence instead of the OOM killer:
`max_file_bytes` (default 4 GiB), `max_cells` (50M) and `max_streamed_cells`
(2B).

`max_cells` is the memory bound, and it applies to work that is
*materialised*: spreadsheets, JSON, and any spec the streaming executor
declines. A cell costs about 122 bytes there, so 50M stands for a ceiling of
roughly 6 GB.

`max_streamed_cells` bounds time rather than memory, because streaming has no
memory cost that follows the cell count — it holds neither the rows nor the
decoded text. `max_file_bytes` is normally what stops a long run first.

A compressed input — gzip, zstd, bzip2 or xz, recognised by its bytes, so a
`.csv` that is really gzip counts — is decompressed once per run into a
temporary copy that every reader then uses, and `max_decompressed_bytes`
(default: `max_file_bytes`) refuses one that would grow past it before the
copy exists. The sidecar fingerprints the compressed file, since that is what
arrives again next month, and records the format. lz4 and zip archives are
refused by name: a zip of several CSVs is a container of members, not a
compressed file.

For spreadsheets the limits are checked against what the file **declares**,
before its grid is allocated. They have to be: a spreadsheet's size is a
claim rather than a consequence, so 899 bytes of `.ods` can ask for a
billion cells, and a limit applied to the table afterwards is a limit
applied after the damage. tdy reads the declared geometry first — from
`content.xml` for `.ods` (whose reader parses eagerly, so this happens
before the workbook is opened at all) and from `<dimension>` for
`.xlsx`/`.xlsm` — and refuses in milliseconds. `max_file_bytes` is applied
to a zip container's *uncompressed* total, which is what has to be held.

The count is of cells that carry a value, not of cells the file mentions:
LibreOffice pads every sheet out to the full 1,048,576-row grid, so counting
the claim would reject almost every `.ods` ever written.

`max_cells` is calibrated from measurement — end to end a spreadsheet cell
costs ~122 bytes and a delimited one ~46 — so 50M is a ceiling of roughly
6 GB. Raise it if you have the RAM and mean it.

## Build & test

```bash
cargo build --release
cargo test --workspace --lib --tests    # what CI runs: over 1,200 tests
python3 gen_fixtures.py                 # regenerate every fixture (needs openpyxl, xlwt and lxml)
```

The suite is unit tests beside the code and one file per subject in `tests/`
and `tdy-tui/tests/`. The ones to know first: `tests/e2e.rs` (the
canonical messy-Excel fixture and SQL end to end); `tests/formats.rs` (what
each extraction and transform *means*, pinned with hand-written specs);
`tests/regression.rs` (one test per defect ever found, each written against
the correct behaviour rather than the observed one); `tests/fixtures.rs`
(exact values — sums, encodings, row counts — read from the committed hard
fixtures); `tests/streaming.rs` (both executors give the same batches over
every text fixture); and `tests/adversarial.rs`, which sweeps every generated
fixture and asserts that tdy never panics, never hangs, and that anything it
can sniff it can also query and reproduce under `--frozen`. The rest pin one
feature each, many of them one target option (`tests/ranges.rs`,
`tests/header_rows.rs`, `tests/na_values.rs`, …).

Everything above runs with `backend = none`; no test needs a network or a
model. The inference tier has its own suite, skipped unless you ask for it
because it costs money:

```bash
export OPENROUTER_API_KEY=...
TDY_LIVE_MODEL=google/gemini-2.5-flash cargo test --test live_backend -- --nocapture
```

It holds the model to the hand-written reference spec: given `umsatz.xlsx` —
title block, two-row merged header, merged Region cells, a subtotal row, a
Total footer, apostrophe-grouped numbers and German month names — the spec it writes must
produce the same sixteen amounts totalling 21'244.25. The *shape* is left to
the model (long or wide are both faithful readings); the arithmetic is not.
`google/gemini-2.5-flash`, `anthropic/claude-sonnet-4.5` and
`anthropic/claude-opus-5.5` pass; `openai/gpt-4o-mini` does not.

Rust ≥ 1.89 (DataFusion 46). The floor comes from the dependency tree —
calamine, the spreadsheet reader — not from this crate, and CI checks it against the
committed lockfile. Outputs Parquet/CSV/NDJSON — drop the Parquet
straight into DuckDB.
