---
paths:
  - "src/console/**/*"
  - "src/{progress,evidence}.rs"
  - "tdy-tui/**/*"
  - "tests/{console,repl}.rs"
---

# The console and the workbench

**The terminal UI is `tdy-tui`, a workspace member** (`tdy` stays the root package so the
published crate keeps its small tree; **CI must say `--workspace`** or cargo builds and lints the
root package alone). The workbench is now its *only* mode — the classic target-only review
screens (`app.rs`, `ui.rs`, and their `tests/render.rs`) were deleted in slice 3 once
Pile/Member/Evidence moved behind the workbench's own `Context`; nothing in the crate reaches
them any more. `remedy.rs` survived that deletion unchanged: it edits the target **textually**
and re-parses to prove the edit took effect (never re-serialises the AST, which would delete
the human's comments), and the workbench's confirm overlay calls it exactly as the classic
accept screen did. The parity tests that used to pin the classic screens' behaviour live on
under the same names inside `tdy-tui/tests/workbench.rs` and `tdy-tui/tests/wb_render.rs`, now
asserting on the workbench's `Context::Member`/`Context::Evidence` instead.
Three rules are load-bearing: acceptance is reachable *only* from the evidence screen and only
one member at a time (`a` elsewhere does nothing, and the gate is the console's own two-step
`.accept` grammar, not a UI-only shortcut); every target write is preceded by a shown diff; and
the remedy menu is ranked by `--propose` (which of the file's columns can actually produce the
declared type) rather than listed in file order — which is why every `.fit` the workbench
dispatches carries `--propose`: the launch line (`.fit T --dry-run --propose`, in
`main::dry_run_target_mode`), `f`'s refit, and `f` on a browser target. Without it
`MemberReport.proposals` is empty and the menu falls back to the file's header in file order.
The "what tdy sees" panel is the **raw head**, read as bytes and shown as text
(`console::raw_head`) — the file's own header spelling and unparsed values, which is what a
`matches` clause needs — and it needs no sidecar, so a refused member (the one whose screen
most needs it) gets it too. For a **workbook** member, `raw_head` also carries `grid`, a
bounded 20x12 read of one sheet (xlguard-bounded, extraction's own `render_cell`), so that
panel shows the spreadsheet's own header spellings and raw values, not just its shape — the
first sheet by default, `[`/`]` in the workbench (File and Member views alike, clamped not
wrapping) or `--sheet NAME` on `.show` stepping to another; "a tab per sheet" is done in this
keyboard form, not as rendered tabs, since two keys already page the one grid the panel has
room for. The remedy menu still falls back to `Problem.header`, which it is built from
regardless of which sheet the panel shows. That read is
**bounded, and says so**: `sheet_grid` is the only place that knows both the cap and the
sheet's true extent, so it appends a `…` cell per row when it clips columns and a final `…`
row when it clips rows — a window shown as if it were the whole sheet is how someone writes a
`matches` clause for a column they never saw. Both renderers also name the sheet the grid came
from (`grid of sheet "N":`), since the panel lists every sheet directly above it. **The workbench draws real widgets, from a palette by meaning** (2026-09-06):
the pile is a ratatui `Table` whose columns are the target's declared columns, each
member's binding under the column it supplies, and `PileReport` now carries what
that needs — `columns` (name, SQL type, nullability, `matches`) and `drift` (the
lock's disagreement with the directory *before* the fit, cleared when a fresh lock is
written), both skipped in JSON when empty. Green fits, red GAP, yellow REVIEW and
"no lock"/"dry run", in the pile, the member view and the browser alike; the selected
row is reversed everywhere, as the browser's `List` already was. The member view's
raw head is sized to its content, its header line colours `--propose` candidates green
and problem-implicated cells (the two `Betrag`s, a long-form holder) yellow, and a
problem renders from `Problem`'s *structure* (tried names and header one per line),
not its CLI prose. Preview, query results (types under the names), the workbook grid
and evidence rows are `Table`s with numerics right-aligned. Two couplings to respect:
`wb_ui::pile_header_rows` is the arithmetic `Workbench::follow_pile_selection` uses,
so the pile's head lines and the table's header row are counted in one place; and
`main_scroll` stays the single scroll offset (the table is fed pre-sliced rows rather
than a `TableState`, which would keep its own). Slice 2a (2026-09-07) added the frame's
chrome: help and confirm are floating popups (`popup_rect` + `Clear`, one cell inside the
pane), help leading with the keys of the *current scope* (`HELP_KEYS` carries a `Scope`;
`current_scope` reads focus and context); the header names root (`~`-shortened, elided
from the left so the target, its lock state and the backend stay whole — `Workbench::backend`
is set by the runtime), plus a DRY RUN badge; the status line spins on `Workbench::tick`
(advanced by the runtime once per loop, zero in tests) and `Workbench::note` strips the
root from paths; the console wraps lines by character (`wrap_line`) and marks a scrolled
transcript; borders are rounded and the browser draws no right border, so the right
column's blocks draw the seam's junctions (`Seams`, `seam_set`) — the main block has no
bottom border because the console's top border is that line, which is why
`main_inner_rows` subtracts one border row for it, not two. Slice 2b: `g`/`G` jump between
members that `needs_attention` (anything not `fits`), `/` toggles `Workbench::pile_filter`
(`PileFilter::Problems` hides the rest; arrows move among `visible_pile_rows`, and the
filter is a workbench preference, not part of the context); a multi-sheet workbook's pane
title names the sheet on show (`sheet 2/3 "Umsatz"`); and a column note in the spec
summary (`column \`name\`: …`) shows the first three raw values of that column under it,
read from the raw head beside it (`decision_examples`: the grid by header cell, a text
file by the extraction's delimiter) — never a guess at which column was meant, so a
column it cannot find shows nothing. **The edit loop** (2026-09-07): `Workbench::after_edit(path, ok)` turns a successful `$EDITOR`
round-trip on the pile's target or a member's sidecar (`watched_files`, sheet sidecars included)
into a dispatched `.fit <target> --dry-run --propose`, through the console like any shortcut;
the runtime stats `watched_files` once a second (`changed_since`, re-baselined after every
command so a fit's own writes are not news) and a change made elsewhere lands in the status
line via `notice_change` as "… changed on disk — f refits", never as a refit nobody asked for.
The draft-merge view was decided against (design page §5). `tdy::progress`
(owned `Sink`, so a fit can run on a spawned task) is what lets the status line narrate; a
transient remark must use `Msg::Note`, never `Msg::Progress`, or the UI stays busy forever and
takes no keys but `q`. The same discipline now reaches query results too:
`progress::Event::Note` carries a low-confidence spec warning from the query pre-pass through
the sink instead of being printed by its caller directly, so the workbench's status line
narrates it and the CLI's `stderr_sink` prints the same text it always did — one event type,
one place either frontend has to handle it.

**The workbench is `tdy-tui` — `browser.rs`, `workbench.rs`, `wb_ui.rs`.**
`browser.rs` is a tree over `console::list_dir` (dirs first, companions folded, confined at the
root); `workbench.rs` is the frame's pure state machine — `Key` in, `WbAction` out, no I/O —
and owns focus (`Tab` cycles console → browser → main), the main pane's `Context`
(`Empty`, `File` with or without a sidecar, `Query`, `Pile`, `Member`, `Evidence`), and every
keyboard shortcut; `wb_ui.rs` reads that state and changes nothing, so `tests/wb_render.rs`
asserts on real drawn text via `TestBackend`. `main_scroll` is **one** offset shared by every
context that scrolls (all of them now), so it resets on every context *change* — Pile↔Member,
into Evidence, into a fresh Query — while a same-path `show_file` update keeps the scroll the
user set. Carrying an offset across is not cosmetic: a paged-down pile then opens a short raw
head past its end, and a blank pane reads as an empty file. **One code path**: a browser or main-pane
shortcut (`s` → `.sniff <selected>`, `f` on a target → `.fit <it>`, `t` → `.edit` the target,
`d`/`D` → mark/`.draft` the marked files, Enter on a directory → `.cd`, Backspace → `.cd ..`)
never acts directly — it produces the identical `WbAction::Dispatch(line)` a typed line would,
so the two cannot drift and the console scrollback is a complete, literal audit trail of the
session. `tests/workbench.rs` pins this as an equality, not a description
(`shortcut_and_typed_line_produce_identical_dispatches_after_cd` and its sibling). The
browser's status column is its own compact glyph vocabulary (`✓ 0.95`, `✗ stale`, `no lock` /
`locked` / `drift (N)`) — deliberately not `render_listing`'s long form (`sniffed 0.95
(heuristic)`, `stale`, …), which stays what `.ls` prints; a 26-column pane has no room for the
long form, and the ruling this slice made is that the browser and `.ls` are allowed to say the
same fact two different ways. **A single background task owns the `Session`**
(`spawn_console_worker` in `tdy-tui/src/main.rs`): the UI sends lines over an unbounded channel
and the worker runs them one at a time, in arrival order — a plain queue standing in for the
console's own one-statement-at-a-time serialization, so two shortcuts fired before the first
finishes cannot run out of order or against two different `SessionContext`s. A `.tdy.sql`
target — named, or the one discoverable file when none is named — opens the workbench rooted
at the target's directory with an initial `.fit <name> --dry-run`: a review tool must not write
on open, so the launch fit never touches the lock or carries over an acceptance, and `f`
refits for real. Anything else (no target and none or several discoverable, a directory, or a
data file) opens the plain workbench, rooted at the directory or, for a data file, its
directory, showing it. `.abort` — Ctrl-C on an empty console prompt dispatches it — discards a
buffered SQL statement, in the workbench exactly as in the plain console; a staged remedy diff
is cancelled separately and locally, with Esc or `n` on the confirm overlay.

**The console is `src/console/`** (`parse` — pure grammar; `Session::run` — one line in, an
`Outcome { echo, text, payload, ok }` out; `line` — the prompt's editor as a state machine;
`repl` — the TTY loop and the piped batch runner). `tdy` with no subcommand and both stdio ends
a TTY now opens the workbench when `tdy-tui` is on `PATH` — the design's §5 end state, landed
with slice 3 (2026-09-02): tdy-tui without a named target IS the workbench, so there is no
longer a wrong place to land someone. Without `tdy-tui` installed it falls back to the console
with a one-line stderr note; piped stdin always batches; `tdy console` still forces the plain
console explicitly, and `tdy ui`/`tdy-tui` remain its other doors. Its `text` is the CLI's text
because `src/commands.rs` produces both — the CLI arms print what `commands::*_text` return,
and `tests/console.rs` asserts the console's `.fit`/`.sniff`/`.draft`/query text equals the
binary's. A completed `CREATE TABLE` statement never reaches DataFusion (which cannot execute DDL):
`Session::create_target` parses it with `Target::parse` and writes it verbatim as
`<table>.tdy.sql` in the session's cwd — refusing to overwrite an existing target unless
the exact statement is repeated (`pending_ddl`, `.accept`'s two-step rule; any other
dot-command or blank line resets it). The query context is deliberately **not** kept across statements (a re-sniff between
two queries would serve a stale `MemTable`). `.accept` is two steps in the session itself
(`pending_accept`), and any other command in between resets it — `.abort` included, since it is
a command like any other, not a special case carved out for the review gate. `evidence` lives in the library
(`src/evidence.rs`); `tdy-tui` no longer re-exports it — every caller inside `tdy-tui` reaches
it as `tdy::evidence` directly.

The console's raw-mode line editor (`src/console/line.rs`, `src/console/repl.rs`) recalls
history by prefix when something is typed (fish's Up: `.sn` then Up skips every `.fit`;
a prefix nothing starts with leaves the draft alone) and plainly when nothing is. It needs
`crossterm` for key events, so `crossterm` is a **direct** dependency of `tdy` itself — root
`Cargo.toml`, not only `tdy-tui/Cargo.toml`. `ratatui` alone stays `tdy-tui`-only, and that
is what the root `Cargo.toml`'s workspace comment now says.

A relative path inside console SQL — `messy('x.csv')`, `dataset('t.tdy.sql')` — joins onto
the **session's** cwd, the one `.cd` moves, not onto the root. That is
`provider::Confinement { root, base }`: `base` is where a relative reference is joined,
`root` is the whole of what is allowed, and `Confinement::at_root` (the MCP server, every
older caller) makes them the same directory. Splitting them is not a convenience — with
`base` fixed at the root, a `.cd sub` followed by `SELECT ... FROM messy('x.csv')` read a
same-named file at the root instead of the one `.ls` had just listed, and exited 0. The
confinement is enforced in `MessyFunc`/`DatasetFunc`, where the file is opened;
`run_sql`'s `RestoreCwd` exists because `prepare_specs` reaches the same file by ordinary
relative I/O against the *process's* directory, and the two routes have to agree.
