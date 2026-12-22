---
paths:
  - "src/{target,conform,lockfile,dataset}.rs"
  - "tests/{conform,dataset}.rs"
---

# Targets, conformance, the lock and `dataset()`

**Slice 1 is in.** `src/target.rs` parses the SQL DDL (via DataFusion's re-exported
`sqlparser`, so the type vocabulary is SQL's and costs no dependency); `src/conform.rs`
proves a spec lands on it by comparing `engine::schema_of(spec)` to `Target::arrow_schema()`
field for field, with no I/O; `tdy check <TARGET> --against <FILE>` is the CI gate.
`tests/conform.rs` carries the assertion the whole layer rests on — that `schema_of` is the
schema execution really produces — swept over 84 fixtures on **both** executors, because a
gate that can disagree with the executor is worse than no gate.

A target holds its columns as **Arrow** types, not `DType`, and that is load-bearing:
`DType::Date` carries a per-file strftime format, so comparing `DType`s would force a target
to pin one, and twelve exports with twelve date formats could never land on one column.

**Slice 3 is in.** `src/lockfile.rs` records what the globs resolved to (members, hashes) and
computes `drift`; `src/dataset.rs` is the `dataset('t.tdy.sql')` provider. Two things there
are the whole point:

- **Membership comes from the lock; `dataset()` never expands a glob.** A glob at query time
  makes the answer depend on the directory, so the same query returns a different number the
  morning after an export lands, with nothing to diff. New/edited/removed member and a changed
  declaration are all *drift*: the query fails naming the file, and `tdy fit` settles it.
- **`target_hash` fingerprints meaning, not bytes** — name, columns, types, nullability,
  matches, options. A comment edit must not void twelve proofs, or people learn to ignore the
  invalidation.

`tdy fit <TARGET>` with no file fits every member and writes the lock — **only if all of them
fit**. A partial lock would make "a dataset silently missing a month" the default outcome of a
bad afternoon.

A member is named relative to the target however its glob is spelled: `lockfile::member_dir`
rewrites an absolute or `./` glob directory that lies inside the target's directory (a plain
`exports/` keeps its spelling), and `--accept`/`.accept` name the argument the same way
(`member::relative_to_target`) before resolving it. An absolute glob used to make the lock's
members absolute paths, and `--accept` could then name them by neither spelling. `tdy draft`
writes a glob relative to the current directory (the MCP server's: its root) only when the
files are in it or below it, and absolute otherwise: a `..` ladder up to a shared `/tmp` was
relative to where the draft ran and named no file from a target written elsewhere.
A lock written before this, holding absolute member paths, is drift once: `dataset()` refuses
it, naming each member as not in the lock, and the next fit re-plans the members under their
relative names and asks for their acceptances again.

The union is one partition read in lock order: conformance already proved every member has an
identical schema, so it is a concatenation with nothing to coerce (an ordinary `UNION ALL`
would let DataFusion widen Int64+Utf8 to Utf8 in silence), and a single partition keeps row
order deterministic for `--frozen`. The scan alone did not: until 2026-12-22 the session ran
with one partition per core, a `WHERE` above the scan was repartitioned round-robin, and two
members' rows came back in either order (`tests/dataset.rs::a_filtered_dataset_keeps_lock_order`).
The session is one partition now; see `provider::session_confined`. A member's sidecar is re-proved against the target on
every query, because a sidecar is hand-editable and that check costs no I/O.
