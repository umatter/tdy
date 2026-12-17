---
paths:
  - "src/profile.rs"
  - "tests/profile.rs"
---

# `tdy profile`

**Profiling is in (2026-10-01).** `docs/design/2026-10-01-profiling.md`; taxonomy K5.
`src/profile.rs` says, per column of the **framed raw table** — the strings `fit` binds
against, after the frame's `transpose`/`skip_rows`/`promote_header` (the same split
`engine::apply_spec_transforms` makes), a region window or a sheet `range`, before any body
transform or cast — non-empty/empty (trimmed; a column's `na_values` count as empty), distinct,
min/max of the raw strings by byte order, the top five, and every **shape** (`profile::shape`:
a digit is `9`, a digit run keeps its length up to 8 and is `9+` past it; a letter is `A`/`a`,
a same-case run `A+`/`a+`; whitespace one space; anything else itself), under the file's own
spelling (`header_origin` — two `Betrag`s stay two `Betrag`s). Three rules hold it to the
design: **it infers nothing and writes nothing** — the frame is a fresh sidecar's
(`sidecar::load_member`), else the sniffer's with `verify: false` and no backend, never saved
(a refused member is the one that most needs it); **the bounds are stated, not hidden** — past
10,000 distinct values a column says `AtLeast(10000)` and gives no top five, past 64 shapes the
rest are one `(other)` row, a shape first seen past the 10,000th tracked is counted only in
`(other)` and sets `shapes_complete: false` (then no renderer names a "most frequent shape" —
it could be the one nobody tracked), and `--head N` sets `complete: false`, which every renderer says on
its *first* line (`commands::profile_heading`, shared by the CLI text and the workbench); and
**it reads what a query reads** — text goes through `stream::framed_rows`, which is
`execute_with`'s own reading half (`drive`: measure, frame the header, hand rows over) without
`Plan::push` or the casts, so memory is O(columns × caps). Measured: a 50 MB CSV with a unique id
column profiles at **12 MB peak RSS, 2.6 s wall** including writing the file
(`tests/profile.rs::profile_streams_a_large_file`, `#[ignore]`, run by hand under
`/usr/bin/time` on the release test binary). Excel, JSON documents and a `transpose` take
`engine::extract` and materialise within `[limits]`. Four doors, one function
(`profile::profile_member`): `tdy profile FILE [--sheet] [--rows A-B] [--column NAME|#N]
[--head N]` (`--json` prints the profile), `.profile` with identical text
(`tests/console.rs` holds them equal), `p` in the workbench's File and Member contexts and on a
browser file (`Context::Profile { profile, selected, detail }`; Enter for a column's detail,
which is `profile_text`'s `--column` output verbatim; Esc back, then closed), and a read-only
`profile` MCP tool confined like the rest. A member's profile is of that member: `--rows` is the
block as its title counts it (1-based, inclusive) — physical lines of a text file, the **sheet's
own A1 rows** with `--sheet` (refused outside the used range, which is named; the heading names
the A1 `range` read) — framed by `fit::region_frame` unless a fresh sidecar reads exactly that
block. `MemberReport.rows` (and `rows_sheet`, when the member's name does not carry the sheet)
is set from the split for every block member, fitted or refused, in a dry run too, so `p`
dispatches `--rows` for every block; `window` keeps meaning the executed spec's own. A member
reference (`report.csv#2`) reads the block its fresh sidecar names and without one is refused as
"no fresh sidecar for report.csv#2 — name the block with --rows A-B …", never as a missing file;
`profile::resolve` splits references and, given a root (console, MCP), confines every candidate
data file before reading a sidecar beside it. A JSON document with several record arrays names
the one read and the candidates in the heading, and `--pointer /q2` picks another. Two columns with one name make `--column NAME` an error offering
`'#3'`/`'#4'`; picking one would be a guess (`\#3` names a column literally called `#3`).
The streamed width is measured only over the rows `skip_rows` keeps (`stream::measure`, at most
`tail` pending widths), as the engine rectangularises after the skip; measuring a skipped title
wider than the table had given the streamed table phantom `col_N` columns. A 103 MB / 3M-row
CSV profiles at 19 MB peak RSS, 4.9 s; its `count(*)` stayed at 76 MB peak across that change.
