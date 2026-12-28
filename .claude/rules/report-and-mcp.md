---
paths:
  - "src/{report,mcp,commands}.rs"
  - "tests/{mcp,json}.rs"
---

# The pile as data, `--json` and MCP

**The pile as data: `src/report.rs` + `--json` + `tdy mcp`.** The fit-the-pile orchestration
(sidecar reuse, acceptance carryover, all-or-nothing lock) lives in `report::fit_pile`,
returning a serializable `PileReport`; the CLI's text is `render_pile_text` over it —
line-compatible with the old output because tests read it — and `--json` (global flag; also
on sniff/check) prints it raw. Each refused member carries `Problem`s with machine-usable
fields (kind, column, want, tried, the file's header, the remedy in `message`).
`src/mcp.rs` serves the same surface over MCP stdio (`tdy mcp --root DIR`): hand-rolled
newline-delimited JSON-RPC (a page of protocol; an SDK would cost a dependency tree and an
MSRV negotiation), handlers call only the non-printing lib functions (stdout is protocol),
every path is confined to `--root` via canonicalisation (`fileio::confine`) — tool args,
refs inside SQL, the members a target's globs resolve to, and lock member paths, enforced
where each file is *opened* (`MessyFunc`, `dataset::resolve`, `fit_pile`), not only in the
pre-parse, because the pre-pass and DataFusion tokenize the SQL independently —
and **acceptance is refused unless the server was started with `--allow-accept`**: the
review gate's whole meaning is that a human judges, so delegation to an agent is the
operator's explicit act, never a default. `tests/mcp.rs` drives it as a subprocess.
