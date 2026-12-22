---
paths:
  - "src/draft.rs"
  - "tests/draft.rs"
---

# `tdy draft`

**`tdy draft` scaffolds a target from a pile** (`src/draft.rs`): sniffs every file, groups
columns by sanitized name, carries verbatim spellings as `matches`, merges types by widening
(Int+Decimal → DECIMAL, anything+Utf8 → TEXT with the conflict named), counts per-file
presence, and hints `date_order`. It deliberately does NOT merge synonyms (`datum`/`date`
stay two visible columns) — the declaration is where a human states intent, so the draft
makes each remaining judgement a one-line edit instead of making it. The emitted SQL always
parses (`Target::parse`), and `tests/draft.rs` pins the round trip: over a pile with one
vocabulary, the *unedited* draft fits every file it was drawn from. A drafted DECIMAL whose
scale is above 6 (the sniffer's cap for money it knows by shape, so the scale came from a
currency-formatted cell holding a float) also declares `round = 'half_away'`, with a comment
calling the scale float noise and naming DOUBLE as the other edit — a later row one place
longer would otherwise refuse the unedited draft (`draft_float_money.xlsx`, generator 18).

The corpus sweep behind this is in `docs/design/2026-12-17-measurements.md`.
