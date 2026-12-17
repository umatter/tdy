---
paths:
  - "src/{jsondoc,numfmt}.rs"
  - "tests/{json,json_large,json_numbers,records}.rs"
---

# JSON: records, and the number reader

**A document is a record (2026-10-02).** `docs/design/2026-10-02-json-records.md`. About 7,900
of the corpus's 8,136 JSON files hold one object each, and tdy declined them or read a
one-element array inside them as the table. `Extraction::Json` gains `record` (serialised only
when true, so no existing sidecar changes): the object at `pointer` (the root when absent) is
ONE row, its keys in the document's own order — `src/jsondoc.rs` is a small ordered parse,
because serde_json is built without `preserve_order` and turning it on would reorder every map
in the tree. Anything but an object there is named and refused; it is never implied. The sniffer
writes it only for a root object with no array in it; one with arrays keeps its array reading
(`messy()` on a document whose point is its `rows` must not start returning one row) and its
note names the record reading. In `fit` the record is one more **frame**: for a root object the
candidates are the record first, then `json_record_pointers`' arrays, through the same
`fit_by_elimination` — so villagerdb's `1-up-cap.json` is the item, by elimination of its three
arrays, not a one-row table of buy prices; two fitting are `AmbiguousFrame` naming `record =
true` and `pointer = "…"`; a root object with no array is fitted directly with no elimination
note. A target column reaches a nested field with `OPTIONS(pointer = '/nh/x')`
(`TargetColumn::pointer`): `matches` binds the top-level key, `fit::pointed_values` reads each
candidate through `engine::json_pointer_value` — the executor's own function — and the
pointed-at values are what is type-checked; the plan carries it as `ColumnSpec.pointer`, so no
executor code is new. One key opened at two pointers is two columns (the collision check keys on
`(position, pointer)`); a NOT NULL column whose pointer finds nothing is refused naming the row;
`conform` enforces a declared pointer as it enforces `epoch`; `target_hash` hashes it only when
declared. `region_read_hint` answers `None` for JSON — a blank line in pretty-printed JSON is
not a table boundary. `tdy draft` reads a pile's root-object documents as records unless every
one is sniffed onto an array at the same pointer: top-level scalars, and every scalar leaf down
to depth 4 named from its path (`games_nh_sellprice_value`) with `matches` and `pointer`
written; a top-level array is one TEXT column of JSON; an array further down cannot be a column
(a pointer onto one is an error) and is named in a NOTE; types are the sniffer's guess over
every value in the pile, in sample-sized chunks widened together; the grouping note compares
top-level keys, since which games a villager appears in is one key's contents. The pile is
`testdata/json_records/` (`20_json_records.py`), and `tests/records.rs` asserts its sums. Review
fixes (same day) that a change here must not undo: "no array anywhere" counts EMPTY arrays —
`{"status":"ok","count":0,"rows":[]}` is zero records, so the sniffer declines it naming the
array, and `fit` falls back to the record frame only when the target binds the envelope's keys
(`sniff::empty_array_record_frame`) — and any member read as one record that holds an empty
array **waits on a person** (`fit::empty_array_reason`, from a plan and a reused non-manual
sidecar alike), because the elimination never saw that array's zero-row reading: a "no results"
month beside siblings settled on `pointer = "/rows"` was served as one row of envelope data; a
root object whose every value is an object is read with a 0.25 doubt, since it may be a map of
records; when no frame of a root object fits, the gap report is the frame that bound the most
declared columns, ties to the sniffer's own (`FrameCandidates::ranked`), so neither an API
dump's real gap nor a record's is buried under another frame's "no column binds"; `jsondoc`'s
duplicate check is a key-to-slot map (a scan made a 200,000-key object take 342 s; 3.9 s to
sniff now); a NOT NULL column whose pointer finds nothing is its own gap
(`Gap::NothingAtPointer`). In the draft, `tdy draft --records` forces the record reading where
every document is read through the same array (which otherwise keeps the array draft, with a
NOTE); a top-level key merges into the same-named column a root array or NDJSON file gave; and a
leaf under a key every file has is "null where absent", not an invitation to `if_missing`.

**JSON data is read by `src/jsondoc.rs`, not serde_json** (2026-10-02). serde_json holds a
number as u64/i64/f64, so `12345678901234567890123` read as `1.2345678901234568e+22` and a
thirty-digit amount lost its tail, silently, on every JSON path; its `arbitrary_precision`
feature keeps the text but changes how every `serde_json::Value` number serialises through
anything else (a `Value` written as TOML became a table), so it was tried and reverted. The
reader is a strict RFC 8259 recursive descent over a `&str` with serde_json's nesting limit
(128), its refusal text, line and column, and its `is_eof` classification — the NDJSON
truncated-last-line diagnosis rests on that — so every message reads as it did. Its `Node` keeps
keys in document order and each number as its source text, rendered into a cell only when one is
asked for (header discovery and the sniffer's walks never render), by **`jsondoc::render`'s
rule**: if serde_json held the number exactly (u64/i64, or an f64 whose shortest rendering
denotes the same real number — compared as normalised decimal digits, never as floats), the cell
is serde_json's rendering (`1e3` → `1000.0`, `-0` → `-0.0`); otherwise it is the source text
verbatim. That is not "nothing moves": a float64 column moves where serde_json was wrong. Built
without `float_roundtrip`, serde_json reads a 17-digit literal as `significand as f64` then one
multiply or divide by a power of ten — two roundings — and lands one ULP off for about one value
in ten (10.6% of a random float column of 595k rows; `0.09743057599473337` read as `…336`). Such
a literal is not exact by the rule, reaches the Float64 cast as written and is parsed correctly
rounded: a correction, pinned by `json_numbers::a_seventeen_digit_double_is_correctly_rounded`.
An integer written without fraction or exponent past u64/i64 is never exact, even when a double
equals it (`100000000000000000000`, not `1e+20`). Every data path goes through it — the record
and array extractions, NDJSON in `engine` and `stream`, `json_pointer_value`'s re-read of a
nested cell (whose JSON text `Node::to_json` writes from the reader's tree, numbers verbatim,
keys sorted and escapes as serde_json wrote them), the sniffer's walks and the draft's leaves.
Two orders are kept on purpose: a record array's header and the sniffer's walks follow the
**sorted** key order `serde_json::Value` gave them (`engine::JsonHeader`,
`Node::sorted_entries`), because a header must not reorder because the reader changed; only a
record's own header is in document order, as before. serde_json stays for tdy's own JSON
(`--json`, MCP, the JSON Schema). `jsondoc`'s differential test reads every JSON fixture both
ways and requires agreement but for inexact numbers. Typing did not change: an integer past i64
stays text or fits a declared `DECIMAL(38,0)`; a long decimal parses exactly into
`DECIMAL(p,s)`, or is refused under the rounding rule. A plain literal (no `e`/`E`) that
serde_json would print in exponent form keeps its written text too (`0.00000123`, not `1.23e-6`;
`0.000000000000000001`, not `1e-18`), because a `DECIMAL` column refuses exponent form and main
refused those values for that reason; a literal written with an exponent keeps serde_json's
rendering as before. And **typing never chooses float64 for a literal no double is** — one
predicate, `numfmt::shape(..).float_unsafe()`, a byte scan with no allocation and no float
arithmetic, asked by the sniffer's sample (`sniff::guess_type`), the draft (which runs
`guess_type` over every value) and the whole-file verification (`stream::verify`, which reads
each float64 column a second time as raw text in the same pass). A literal is unsafe when (a) it
carries more than 17 significant digits, counted on the mantissa's digits with leading and
trailing zeros (fractional or an integer's) not counted, or (b) it is written as an integer that
is not exactly a double (its odd part `d >> t * 5^z` reaches 2^53 — integer arithmetic:
`9007199254740993` is unsafe, `9007199254740992` and `18014398509481984` are not). Within 17
digits a double reads the nearest value, which is float64's nature, so `0.12345678901234567` and
`%.17g` output (`43.789593000000004`) stay float64 — a round-trip test was tried first and moved
127 real files for exactly such literals. A column holding an unsafe literal is `DECIMAL(38, s)`
when every value fits (no exponent, no integer past i64, integer digits plus scale at most 38),
TEXT otherwise, each with a note naming the value and what a float64 would read it as; an
integer past i64 beside fractions is TEXT, as a column of such integers already was. The scale
of a DECIMAL chosen from the sample is the sample's, and a later longer value is rounded
half-away with its note, as for every sniffed decimal; one chosen by the whole-file pass is the
widest scale any value in the file has. In a draft, a column some file typed away from float64
for such a value is never widened back to DOUBLE by another file's floats (`merge` would):
`draft::settle_no_double` measures every value of every file holding it as float or decimal —
DECIMAL(38, widest scale) when all fit, with a comment naming the value and no rounding, TEXT
with the "settle it" comment otherwise; rounding is declared only when a sighting could not be
measured (a block framed from a scratch copy). It finds such a column by the sniff note's words
(`sniff::NO_DOUBLE`, `no_double_value`). Float+decimal with no such value still widens to
DOUBLE. `--quick` skips the whole-file pass and says so — including that such a literal past the
sample is then read rounded without a word; a target that declares DOUBLE is the person's choice
and `fit` does not audit it.

Sweeps and costs are in `docs/design/2026-12-17-measurements.md`.
