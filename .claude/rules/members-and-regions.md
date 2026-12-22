---
paths:
  - "src/{member,report,sidecar,magnitude,fit,draft}.rs"
  - "tests/{regions,dataset}.rs"
---

# Workbook members, the magnitude check, and regions

**Workbook members are in (2026-09-07).** `docs/design/2026-09-07-workbook-members.md`. A member
is `(path, sheet: Option<String>)` — `src/member.rs`'s `MemberRef`, two fields in the lock and
the sidecar fingerprint, textual `book.xlsx#Q1` only where a person reads or types it (report,
`_member`, `--accept`, `.accept`, `exclude`), and a typed reference is **resolved against the
members that exist** (`MemberRef::resolve`), never split by rule. A sheet member's sidecar is
`<file>#<sheet>.tdy.toml` (`sidecar::load_member`/`save_member`; the old forms are the `None`
case). `fit_pile` asks `fit::discover_sheets` which sheets pass the gates: none or one keeps a
plain member (the `one_fits` fixture and every existing lock are unchanged); several become one
member per sheet, each fully fitted by `fit::fit_sheet` and carrying a note naming the sheets
that did not fit. The single-file `fit()` still refuses several fitting sheets with
`AmbiguousFrame` — "the spec for this file" has no single answer; the pile is where "which
members?" is asked. **Drift is per file**: the file's hash covers every sheet, so a changed
workbook is one `Changed` and the refit rediscovers the sheet set; `Duplicated` is per (path,
sheet). `dataset()` never lists a workbook's sheets itself. Regions (several tables stacked in
one text file or sheet) landed 2026-09-08 — see **Regions are in** below. Follow-ups from its
review, landed the same day: `MemberRef::resolve` returns `Err(candidates)` when a reference
could mean two members (a `#` in both a file name and a sheet name), and every caller names both
rather than picking one; `EntryStatus::Sheets(n)` is what `.ls` (`sheet specs (n)`) and the
browser (`✓ n sheets`) say about a workbook expanded into sheet members, `Stale` if any sheet
sidecar is; the workbench's fallback remedy excludes the sheet member by name, not the whole
workbook; and a pile with sheet **or region** members says "member(s)" where a plain pile says
"file(s)". `tests/dataset.rs::acceptance_is_per_sheet_member` is the end-to-end proof that
`--accept` takes one sheet's judgement and leaves its sibling alone. **The magnitude check**
(`src/magnitude.rs`, 2026-09-07): with three members or more, each member's median absolute
value per numeric column (a bounded typed head, `engine::preview`) against the median of those
medians — a member counts for a column only with at least `MIN_ROWS` (5) non-null values in it,
because a one-row file's "median" is that row and a pile of small files would be flagged on
ordinary variation (0.3.1) — 10× above or below is a review reason recorded in the **lock, not
the spec** — a fact about the pile — and the console's `.accept` reads both places. Medians, not
totals, so a partial month is a non-event. A member it cannot judge (under `MIN_ROWS` values, or
fewer than `MIN_MEMBERS` members with a typical value) gets a `unit not checked:` note under it
instead of silence, in piles of two or more.

**Regions are in (2026-09-08).** `docs/design/2026-09-08-regions.md`. A member
is now `(path, sheet, region)` — `MemberRef` in `src/member.rs` gains a third
field, `region: Option<u32>`, the 1-based ordinal of a table stacked in a file
or sheet, counted in file order. Textual form is `report.csv#2` (a text file's
second block) or `book.xlsx#Q1#2` (sheet `Q1`'s second block); `MemberRef::resolve`
tries every right-to-left split, including a region candidate whenever the
rightmost segment parses as a positive integer, and keeps only members that
exist — `Q2` is a sheet, `2` is a region, and a sheet literally called `2`
alongside two regions is the ambiguity the resolver names, exactly as a sheet
name already is. The sidecar is `report.csv#2.tdy.toml` /
`book.xlsx#Q1#2.tdy.toml` (`sidecar::sidecar_path_for(file, sheet, region)`,
`load_member`/`save_member`); `EntryStatus::Regions(n)` is what `.ls` and the
browser say about a file split into region members; the lock's `Member.region`
and `Drift::MixedGranularity` extend to the triple, since a file listed whole
and by region is the same mistake as whole and by sheet.

Mechanically a region is a **row window**, not a name that carries its own
rows: `Extraction::Delimited` gains `region: Option<RowWindow>`
(`{ start, end, ordinal }`, 0-based half-open raw physical line numbers of the
file — physical, so a record carrying a quoted newline occupies as many
indices as it spans lines, which is what `regions_of` counted; both
`extract_delimited` and `stream.rs`'s `advance_raw_index` advance by
`1 + embedded`, and subtracting the embedded newlines instead (the first cut)
shifted every later block's window up by one and ate its header — applied
before anything else — `skip_rows`, `promote_header` and every transform act
inside the block, exactly as they act on a whole file). A sheet has no
row-window field at all — `range` already says which rows — so a sheet region
carries only `region_ordinal: Option<u32>` beside the `range` `fit::fit_region`
writes. Detection is `engine::regions_of(path, sheet, limits) -> Result<Regions>`:
it splits at runs of blank lines or rows, keeps blocks of at least three rows,
and returns nothing when the file has exactly one run at all — a table with
blank padding above or below it is not split. It returns what it *dropped*
alongside what it kept (`Regions { windows, dropped, block_width, window_widths, window_widest }`): with a
window applied nothing reads a run below the minimum, so every member of the
file names those lines in a note the CLI prints, and a dropped run is a review
reason (`Regions::table_shaped`) by either of two rules — any of its rows holds
two or more non-empty fields, or its first row is as wide as the first kept
block's; the `>= 3` rule says a `Total;;1500` line is not a table, and a person
rules on whether it was data, while one cell per row over a wider table (a
banner, footnotes) asks nothing. Each rule alone was tried and missed data:
same width alone missed a recap block and a 72-cell "US population" row under
a block that opens with a one-cell title; two-fields alone missed a one-column
table's own continuation. Text fields are counted by `nonempty_fields`, which
opens a quote only at a field's first byte — `Rohr 12";5;60.00` is three
fields, not one. Those blocks are *candidates*: `fit::gate_regions`
tries each against the target with the cheap gates, in the frame `fit_region` will fit, and
only the blocks that pass are members — got wrong first, when every run of three rows became
one, so a title banner was a member that fit nothing and the workbook sweep refused 15 of 16
workbooks; a failing block now joins the dropped runs (survivors renumbered), and none passing is the file read whole with no
region notes. A block whose own frame promoted no header is not a candidate
either (`fit::promotes_header`): a blank row proves a boundary, a header is what
tells one block from the next, and a headerless banner or two-cell footnote block
passed a positional `col_N` target's gates by position alone and stood in for the
sheet — the corpus's ttb workbook, which is now read whole as before regions. Nor is
a block that binds none of the declared columns, which under an all-`if_missing`
target "fit" as rows of NULLs. When no block passes, the file is read whole — and
if the split saw a block with its own header there and the target binds by name
(`Target::names_a_column`: a column not named `col_N`, or one with `matches`), that
member carries a review (`the split found a table with its own header at lines a–b
that does not fit …`), since a by-name target missing a headed table is evidence
the whole-file reading is wrong. A purely positional target binds by position by
construction, so the same failure is no such evidence — and asking on every such
sheet (15→33 reviews in the corpus sweep, first cut) is a question always answered
yes, which trains people to answer without reading. And only when the missed
block's promoted header is plausible (`fit::header_is_plausible`: no cell parses as a
number over a numeric column) — the block sniffer promoted `Alabama | 88165 | 0 | n/a`
in the corpus's ADP-31 state tables, a data row, and asked a false question on 13
sheets; such a block gets a note (`the split found a block at lines … whose header
reads like data`) instead. The test decides only whether to ask, never which blocks
are candidates. Its cost: a by-name target that misses a year-headed block
(`STATE;2008;…` over numbers) gets the note, not a review. All-headerless or
all-banner files stay unreviewed. A one-row run as wide as the block directly below
it, blank lines between, is that block's header cut off by a blank row — but only
for a block whose own frame promoted no header (`Regions::header_run`,
adopted by `fit::frame_blocks`, which `draft` shares; both executors skip the
blank row inside the window). Adopting on width alone made `Meier;Bern` the
header of a headed `Name;City` table and `Name|City` a data row, silently;
not adopting at all left a headerless block bound as `col_N`. Since 2026-10-01 the
adopted run may be title lines and the header in one run, as official statistics lay
them out (`Regions::header_run`: the run's *last* row as wide as the block, a window
above or a dropped run) — but only when the adopted frame's header ends on the run's
last row and passes the gates; otherwise the block is framed as before. `fit` adopts it
also over a promoted header that reads like data, and then the member waits on a person
(`row a (…) is read as data under the header adopted from lines x–y — accept only if
that row is data, not this table's header`), never a note alone: `Sales report;Q1 2025`
over `State;2024` is that shape, and a note let its unedited draft serve `State | 2024`
as a row (2624, not 600). `draft` never adopts over a promoted header
(`fit::Adoption::Draft`). The text sniffer skips a leading run of lines whose only filled field is
the first (`Table 1. …;;`, a title padded to the table's width as Excel writes CSV) as it
skips one-field ones — but only when the row after the run is then promoted as the header
with two or more filled fields, and never when the run reaches the end of the probe; a
single column with a trailing `;`, a headerless file whose first record has empty fields
and an `id;;;` first row are "first cell only" too, and the first cut cut their rows. So
`regions_padded_titles.csv` gives the three members its sheet layout does. ADP-31's run above the states ends in the "United States" total, so it is
not adopted and that sheet is still read whole. It streams the text
(`regions_of_lines`) rather than materialising it, so memory is O(runs), not
O(file): measured 3.9 MB peak RSS on a 50 MB fixture
(`tests/regions.rs::regions_of_streams_a_large_file`, `#[ignore]`, run by hand
under `/usr/bin/time`, since a peak-RSS claim is not a `cargo test` assertion).
`draft_target` pays this same streamed pass once per text file, on top of the
sniff's own whole-file type verification: measured on a debug build over a
50 MB single-block CSV, `tdy draft` wall time moved from ~37.6 s with the
regions pass skipped to ~39.2 s with it in, a ~4% cost. Counting every line's
non-empty fields for `table_shaped` (2026-10-01) took it to ~49.0 s against
~37.3 s (+31%, three runs each); one `match` per byte in `nonempty_fields`
brought it to ~44.1 s against ~37.7 s, ~17% — under the ~25% that would call
for more, so it is left there.

The review line: several blocks means `report::expand_units` gives each its
own member, each carrying the review reason built there — "table `i`
of `n` in this file, split at blank rows — accept only if it is the same kind
of table as the others" — and `dataset()` refuses it until
`--accept report.csv#2` (or `.accept` in the console); exactly one proper
block means one plain member with the window and a note, **no review** —
but only when nothing table-shaped was discarded, because the elimination
proves the block is the only *reading*, never that the lines outside it were
not data. A region sidecar is trusted for exactly one block and both places
that say which are hand-editable, so `load_member` requires `source.region`
and the ordinal the spec's own window carries to agree, and `fit_pile`
refuses to reuse a spec whose window is not the block the split found — a
text window by its lines, a sheet block by the A1 `range` and ordinal that
`fit::block_a1` computes for the frame too; without those two, an edited window
made two members total one block twice, and a sheet block renumbered when one
more block passed the gates was read twice (3300.00 where the file held
2406.00). tdy's own sidecar that disagrees is re-planned with a note naming
both windows (`sidecar window was …; re-planned`), acceptance not carried; a
`manual` one is `CONTRADICTS`, a person's to settle. A sidecar the
loader *refuses* is still re-planned, never a hard failure, but the refusal is
now a note on the member (`sidecar refused: …; re-planned`) — discarding a
person's edit in silence left the member reading exactly as before with
nothing to say why. Two members with one name (a file literally called
`report.csv#2` beside a split `report.csv`) share one sidecar path and cannot
be two specs, so `expand_units` refuses the whole pile before anything is
fitted rather than letting the collision surface at `--accept`. The same
collision reaches `exclude`, which is applied twice — as a glob over files in
`lockfile::resolve_excluded`, then as an exact member reference in
`expand_units` — so one entry matching in both passes dropped a file *and* a
block and still exited 0; an entry that matches both is now refused as
ambiguous, which is why the glob pass reports what it removed instead of the
member pass walking the directory again. And when a
plain member reuses a hand-written *whole-file* spec, the split's dropped-run
note and review reason are reworded rather than attached — that spec reads
those lines, so the question becomes whether reading the whole file is
intended, and the gate stays. `fit::region_frame`
frames a block from the block's own rows — a text block sniffed as its own file
(`sniff::sniff_text_block`), a sheet block as a sheet of its own
(`sniff::frame_excel_block`) — because the whole file's frame let a banner
choose the separator and count itself into a `skip_rows` that, inside the
block, deleted rows the block does have; a sheet block's A1 `range` has to be
offset by the used range's own start (`col_letter`), since `regions_of` counts
rows of the used range, not of the sheet, and the naive address read a sheet
whose data starts at C5 against blank margin instead. A sheet passes
`discover_sheets` through its blocks too, but only when exactly one passes and
nothing table-shaped was discarded: sheet expansion asks nobody. `tdy draft` gains the
same split (`sniff::sniff_text_block`, via a scratch file), skipping a block with one
field per line (named in a `NOTE`, so the unedited draft of a banner-topped export fits),
drafting from the block whenever the split separated anything (one block with a dropped
line above it used to fall through to a whole-file draft that declared the title line's
values as columns, and the fit then read the real header as a data row, silently). A
workbook is split the same way since 2026-10-01, on the sheet the whole-file sniff reads
(`sniff::pick_sheet`, `fit::frame_blocks` over an `OpenSheet`), its blocks labelled as
`fit` names the members (`book.xlsx#i` — a one-sheet workbook's member stays plain); a
sheet under a banner used to draft positionally (`col_N`) from the whole-sheet sniff.
Draft skips, besides one-field banners, a block that is no `fit` candidate
(`FramedBlocks::draft_kind`: no promoted header, or on a sheet one that reads like data —
`regions_footnoted.xlsx`'s two-cell footnotes, ADP-31's states) and, when no block is
left, drafts the file whole, as `fit` reads it. A text block whose promoted header reads
like data is drafted from its own frame, as before (`State;2024` under a title line); one
under a run of title lines and a header makes the file drafted whole, with a NOTE. A sheet of a workbook
with several is drafted from its blocks only when one table is left and nothing
table-shaped (the condition on which `discover_sheets` admits it): split otherwise, the
draft fit no sheet, and the corpus sweep's ttb, ADP-31 national and occupational-health
workbooks were refused (`regions_{footnoted,three}_sheets.xlsx`). Every other block's
columns are drafted separately, naming which block each came from; presence and
heterogeneity notes count physical files, not blocks — got wrong first, when
the grouping note fired across one file's own blocks as though they were
unrelated files. `source_name` gains `from = "region"` (`SourcePart::Region`),
the block's ordinal as a column. The workbench carries `MemberReport.window`;
a region member's title reads `report.csv#2 · rows 6–9` (1-based, inclusive);
the raw head bolds the rows inside the window, dims the rows outside it, and
puts the `--propose`/problem marks on the *block's* own header line
(`window.start`, not line 0), which keeps them since that line is inside the
window. `watched_files` watches `report.csv#2.tdy.toml`, the sidecar a region
member actually has.

Follow-ups from its own review (2026-09-08): the two filesystem fallbacks
that resolve a typed member reference — `sidecar::resolve_ref` and the
console's `.accept` — asked only whether a sidecar path *existed*, and
`report.csv#2.tdy.toml` is the path of sheet `"2"` and of region 2 alike, so
`MemberRef::resolve` saw two candidates and `tdy validate`, `tdy check
--against` and `.accept` could not name a single region member.
`sidecar::declares_member` reads the sidecar's own `source` block instead;
one file, one declaration, at most one true candidate. `sheet_sidecars`'s
numeric-tail exclusion has a floor of 1 (`is_ordinal`), so a sheet literally
named `0` is listed again. `stream`'s past-the-end refusal mirrors
`engine`'s `raw_index <= start` rather than "no rows", so a window on blank
lines inside a file is empty on both executors instead of missing on one.
`tdy fit TARGET FILE` on a stacked file names the split it did not do
(`fit::stacked_note`). `tempfile` is a dev-dependency again: `draft`'s block
sniff takes its scratch file from `fileio::scratch_file`, inside the
process-lifetime cache `clear_cache()` already removes.

Out of scope, named on the design page: tables sitting **beside** each other
in a sheet (a two-dimensional segmentation problem a declared `range` already
answers by hand), splitting on anything other than blank rows, and a region
inside a JSON document — a JSON array's frame question belongs to the pointer,
not to this.

The multi-sheet sweep is in `docs/design/2026-12-17-measurements.md`. Re-run `scripts/sweep_workbooks.py` after touching
discovery.
