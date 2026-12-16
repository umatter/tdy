//! The console: one grammar for the plain REPL, the batch runner and the
//! workbench. See docs/design/2026-09-01-console-and-workbench.md.
//!
//! `Session` is the whole of the console's state and behaviour: it owns the
//! working directory, runs one line at a time through [`parse`] and its own
//! `dispatch`, and returns an [`Outcome`] rather than printing — nothing in
//! this module writes to stdout or stderr, so the same session drives the
//! plain REPL, a batch runner and (eventually) the TUI workbench identically.
//!
//! This task lands the skeleton: `.help`, `.quit`, `.cd`, `.ls`, and the
//! error path every other dot-command falls into until its own task lands.
//! Every command that names a path — implemented or not — is confined to
//! the session's root before anything else happens to it, because
//! confinement is a safety property of the session, not a feature that
//! ships with each command.

pub mod parse;
pub mod line;
pub mod repl;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::config::Config;
use crate::progress;
pub use parse::{parse, Command, ParseError};

/// The result of running one line: what to show, and what it means.
#[derive(Debug)]
pub struct Outcome {
    /// The line as the frontend should echo it (empty when the caller
    /// already knows what it typed, e.g. a REPL that echoed as it read).
    pub echo: String,
    /// Human-readable text — what the CLI would have printed.
    pub text: String,
    pub payload: Payload,
    pub ok: bool,
}

#[derive(Debug)]
pub enum Payload {
    Nothing,
    /// An incomplete SQL statement was buffered; nothing ran.
    // constructed from Task 8 (multi-line SQL assembly)
    Continue,
    Quit,
    Listing(Vec<Entry>),
    Shown { path: PathBuf, raw: RawHead, spec: Option<SpecSummary>, stale: bool },
    // constructed from Task 6 (.sniff)
    Sniffed { path: PathBuf, spec: SpecSummary, preview: Table, kept_existing: bool },
    // constructed from Task 7 (.draft)
    Drafted { ddl: String, wrote: Option<PathBuf> },
    // constructed from Task 6 (.fit / .check)
    Fitted(crate::report::PileReport),
    // constructed from Task 9 (.accept)
    Evidence { target: PathBuf, member: String, rows: Vec<crate::evidence::Evidence> },
    // constructed from Task 8 (bare SQL)
    Query(Table),
    /// `.profile`: what each column of the framed raw table holds.
    Profile(crate::profile::Profile),
    /// The frontend runs `$EDITOR` on this path (the session cannot own the
    /// terminal).
    // constructed from Task 7 (.edit)
    Edit(PathBuf),
    Error { message: String },
}

/// One entry in a `.ls` listing.
// `Eq` is dropped even though the brief's sketch derives it: `EntryStatus`
// carries an `Option<f32>` (confidence), and `f32` is not `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Relative to the listed directory; directories end with `/`.
    pub name: String,
    pub kind: EntryKind,
    pub status: EntryStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Dir,
    File,
    Target,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EntryStatus {
    /// A directory, or a file with no sidecar.
    None,
    Sniffed { confidence: Option<f32>, method: String },
    Stale,
    /// A target with no lock.
    NoLock,
    /// A target with a lock and no drift.
    Locked,
    /// A target whose lock disagrees with it in N places.
    Drift(usize),
    /// A workbook expanded into sheet members: no plain sidecar, N sheet
    /// sidecars beside it, all fresh.
    Sheets(usize),
    /// A file split into stacked regions: no plain sidecar, N region
    /// sidecars beside it, all fresh.
    Regions(usize),
    /// No sidecar: a `plans = 'lock'` target beside it holds this member's
    /// plan, recorded against the bytes on disk now.
    InLock,
}

/// A table of results, as text — what `.sniff`'s preview, a `.fit` dry run
/// or a bare SQL query prints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub types: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total: usize,
    pub truncated: bool,
}

/// The raw head of a file, for `.show` — what tdy sees before any spec is
/// applied.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawHead {
    pub lines: Vec<String>,
    pub truncated: bool,
    /// Excel/ODS only: (sheet name, rows, cols) per sheet.
    pub sheets: Vec<(String, usize, usize)>,
    /// The raw grid of one sheet — `grid_sheet` names which — holding the
    /// file's own header spelling and raw values, up to a small cap. The
    /// first sheet unless `--sheet` picked another; empty for text files.
    ///
    /// A read the cap clipped says so *in here*: `engine::sheet_grid`
    /// appends a `…` cell to every row when it cut columns and a final
    /// `["…"]` row when it cut rows, so `truncated` above keeps its
    /// text-file meaning and every renderer marks a clipped grid without
    /// knowing what the cap was.
    pub grid: Vec<Vec<String>>,
    /// Which sheet `grid` shows — the first sheet unless `.show --sheet`
    /// (or the workbench's `[`/`]`) picked another. `None` when `grid` is
    /// empty or the file is not a workbook. Renderers print this, never
    /// re-infer `sheets.first()`: once the grid is selectable, inferring
    /// would caption the wrong sheet — a silently wrong answer.
    pub grid_sheet: Option<String>,
}

impl RawHead {
    /// The widest line a renderer will draw for this head: the longest
    /// text line, sheet line, or grid row (cells clipped as the renderers
    /// clip them, joined with one space).
    pub fn max_width(&self) -> usize {
        let text = self.lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        let sheets = self
            .sheets
            .iter()
            .map(|(n, r, c)| format!("sheet \"{n}\": {r} row(s) x {c} col(s)").chars().count())
            .max()
            .unwrap_or(0);
        let grid = self
            .grid
            .iter()
            .map(|row| row.iter().map(|c| c.chars().count().min(14)).sum::<usize>() + row.len().saturating_sub(1))
            .max()
            .unwrap_or(0);
        text.max(sheets).max(grid)
    }
}

/// A rendered `ParseSpec`, for `.sniff` and `.show`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecSummary {
    pub method: String,
    pub confidence: Option<f32>,
    /// Compact JSON of `spec.extraction`.
    pub extraction: String,
    /// Compact JSON per transform, in spec order.
    pub transforms: Vec<String>,
    /// (name, source, dtype as `describe_dtype`).
    pub columns: Vec<(String, String, String)>,
    pub notes: Vec<String>,
}

/// Guards every place this module changes the *process's* actual working
/// directory (`.cd`, `.draft`'s brief realignment so `draft_target` sees
/// the same cwd-relative shape `tdy draft` does, and `run_sql`'s — see
/// `Command::Cd`, `Command::Draft`, `Session::run_sql`). A `Session`'s own
/// `cwd` field is what every other method actually resolves against, so in
/// production — one session per process — this lock is never contended. It
/// exists for the test binary, where multiple `Session`s in the same
/// process race on this one piece of real OS state.
///
/// `tokio::sync::Mutex`, not `std::sync::Mutex`: `run_sql` holds the guard
/// across an `.await` (the flip must span the whole query, not just the
/// `set_current_dir` call — see its doc comment), and a `std::sync::Mutex`
/// guard held across an await point makes the enclosing future `!Send`,
/// which broke `tokio::spawn(session.run(...))` — exactly how the workbench
/// slice is designed to drive it. Tokio's mutex has no poisoning, so there
/// is no `into_inner()` to unwrap here.
static CWD_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// RAII guard shared by `.draft` and `run_sql`: flips the process's actual
/// working directory to `dir` for the duration of a call that — unlike the
/// rest of this module — consults process cwd rather than `Session::cwd`
/// (`draft_target`'s bare-name table-naming convention; SQL's relative
/// `messy()`/`dataset()` paths, resolved by `provider::prepare_specs`'s
/// pre-pass). Held under `CWD_LOCK` for its whole lifetime — the flip, the
/// call, and the restore — including across an `.await` in `run_sql`'s
/// case, which is exactly why `CWD_LOCK` is a `tokio::sync::Mutex` rather
/// than a `std` one (see its doc comment). Restores the previous directory
/// on drop, including on an early return via `?` inside the wrapped call
/// or an unwinding panic — a sniff or a query failure must not leave the
/// process pointed at this session's cwd forever. `.cd`'s own, permanent
/// flip does not use this: it has nothing to restore to.
struct RestoreCwd {
    _lock: tokio::sync::MutexGuard<'static, ()>,
    prev: Option<PathBuf>,
}

impl RestoreCwd {
    async fn to(dir: &Path) -> Result<RestoreCwd> {
        let lock = CWD_LOCK.lock().await;
        let prev = std::env::current_dir().ok();
        std::env::set_current_dir(dir)?;
        Ok(RestoreCwd { _lock: lock, prev })
    }
}

impl Drop for RestoreCwd {
    fn drop(&mut self) {
        if let Some(p) = self.prev.take() {
            let _ = std::env::set_current_dir(p);
        }
    }
}

pub struct Session {
    root: PathBuf,
    cwd: PathBuf,
    cfg: Config,
    quit: bool,
    sql_buffer: String,
    output: Option<(PathBuf, crate::provider::OutputFormat)>,
    /// The review gate's own memory: set by `.accept`'s step one (evidence
    /// shown, nothing written), cleared by anything except an identical
    /// repeat of that same line — see `run`'s reset rule.
    pending_accept: Option<(PathBuf, String)>,
    /// A typed `CREATE TABLE` whose target file already exists: step one
    /// refused the overwrite and remembered (path, the statement's trimmed
    /// text); only the *same statement repeated* — recalled with ↑, or
    /// pasted again — performs it, mirroring `.accept`'s two-step grammar.
    /// Cleared by any dot-command or blank line in between (`run`'s reset),
    /// and by any completed statement that is not this one (`run_sql` and
    /// `create_target` both settle it).
    pending_ddl: Option<(PathBuf, String)>,
}

impl Session {
    /// `root` is canonicalised; `cwd` starts at root. `cfg` is what the
    /// commands run with (backend, limits).
    pub fn new(root: &Path, cfg: Config) -> Result<Session> {
        let root = root
            .canonicalize()
            .with_context(|| format!("cannot open root {}", root.display()))?;
        Ok(Session {
            cwd: root.clone(),
            root,
            cfg,
            quit: false,
            sql_buffer: String::new(),
            output: None,
            pending_accept: None,
            pending_ddl: None,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }
    #[allow(dead_code)] // no command reads the config back yet; kept for Task 6+ (`.sniff --hint`, `.fit`, ...)
    pub fn cfg(&self) -> &Config {
        &self.cfg
    }
    /// Set by `.quit`; frontends check it after each `run`.
    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// The target and member `.accept` is waiting to hear repeated back, if
    /// any — a frontend can use this to show "press again to confirm"
    /// without re-deriving the rule itself.
    pub fn pending_accept(&self) -> Option<(&Path, &str)> {
        self.pending_accept.as_ref().map(|(p, m)| (p.as_path(), m.as_str()))
    }

    /// Resolve a user-supplied path against cwd and confine it to root.
    ///
    /// `fileio::confine` already distinguishes the two ways this can fail —
    /// the path does not exist at all, or it exists but resolves outside
    /// `root` — and its own message says which (the escape case's message
    /// contains "outside"; the missing-file case's says "does not exist").
    /// That distinction matters to a person typing at a prompt (a typo is
    /// not an escape attempt), so it is preserved here, not collapsed.
    pub fn resolve(&self, p: &str) -> Result<PathBuf> {
        let joined = self.cwd.join(p);
        crate::fileio::confine(&joined, &self.root).with_context(|| p.to_string())
    }

    /// Resolve a file or a member reference (`book.xlsx#Q1`,
    /// `report.csv#2`) against cwd, confining the data file it names to
    /// the root. Returns the data file, the sheet and the region.
    pub fn resolve_member(&self, p: &str) -> Result<(PathBuf, Option<String>, Option<u32>)> {
        let joined = self.cwd.join(p);
        crate::profile::resolve(&joined, Some(&self.root), self.cfg.limits).with_context(|| p.to_string())
    }

    /// Resolve a path that names something not written yet — `.draft --to`
    /// and (Task 8) `.output` — by confining its *parent directory* rather
    /// than the path itself: `fileio::confine` canonicalises, which a
    /// not-yet-existing file cannot survive. The parent must exist and
    /// resolve under root; the file name is appended to its canonical form
    /// so a parent reached through a symlink still lands where root says it
    /// does.
    fn resolve_new(&self, p: &str) -> Result<PathBuf> {
        let joined = self.cwd.join(p);
        let name = joined.file_name().with_context(|| format!("{p}: not a file name"))?.to_owned();
        let parent = match joined.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let confined_parent = crate::fileio::confine(parent, &self.root).with_context(|| p.to_string())?;
        Ok(confined_parent.join(name))
    }

    /// Globs expanded against cwd, each result confined. Errors if a glob
    /// matched nothing.
    pub fn expand(&self, patterns: &[String]) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for pat in patterns {
            let hits = crate::lockfile::expand_glob(&self.cwd, pat)?;
            if hits.is_empty() {
                bail!("{pat}: no file matches");
            }
            for h in hits {
                // Literal (non-glob) patterns pass through expand_glob
                // unchecked, so a hit here can still be a plain typo, not
                // an escape — see resolve()'s doc comment.
                out.push(crate::fileio::confine(&h, &self.root).with_context(|| h.display().to_string())?);
            }
        }
        Ok(out)
    }

    /// One line in, one outcome out. Never panics on input; never prints.
    ///
    /// A line starting with `.` is a dot-command, dispatched immediately;
    /// anything else is SQL, buffered until a `;` ends the statement
    /// (sqlite's rule — see `parse`'s module doc). A dot-command typed while
    /// a statement is pending discards the buffer and says so: silently
    /// dropping half-typed SQL would be its own kind of wrong answer.
    pub async fn run(&mut self, line: &str, progress: Option<&progress::Sink>) -> Outcome {
        let trimmed = line.trim_end();
        let is_dot = trimmed.trim_start().starts_with('.');
        // The review gate's second step is reachable only by literally
        // repeating the same `.accept TARGET MEMBER` line back — anything
        // else in between resets it to step one: any other dot-command, an
        // unparsable line, a completed SQL statement, a fragment that only
        // extends the SQL buffer (`Continue`) without running anything, and
        // a blank line (bare Enter is still "a line that is not that exact
        // `.accept`", and the invariant is ANY other line resets it) — so
        // this runs before the blank-line early return below, not after it.
        // Decided from the parse, before dispatch, parsed once here and
        // reused below rather than parsed again.
        let dot_parsed = is_dot.then(|| parse(trimmed));
        if !matches!(&dot_parsed, Some(Ok(Command::Accept { .. }))) {
            self.pending_accept = None;
        }
        // The DDL overwrite's step two follows the same reset rule, EXCEPT
        // that a non-dot line may be a fragment of (or the whole of) the
        // repeated statement itself — so only dot lines and bare Enter
        // reset it here; a completed statement settles it below
        // (`create_target` on the exact repeat, the clear before `run_sql`
        // for anything else).
        if is_dot || (trimmed.trim().is_empty() && self.sql_buffer.is_empty()) {
            self.pending_ddl = None;
        }
        // `.abort` is the explicit spelling of "discard whatever SQL is
        // buffered" — handled here, ahead of the generic "a dot-command
        // interrupts a pending statement" note below, so it reports its own
        // outcome (including "nothing pending") instead of that note firing
        // first and stacking a second, redundant line under it.
        if matches!(&dot_parsed, Some(Ok(Command::Abort))) {
            let text = match self.discard_pending() {
                Some(sql) => format!("note: discarded incomplete statement: {}\n", first_line(&sql)),
                None => "nothing pending\n".to_string(),
            };
            return Outcome { echo: trimmed.to_string(), text, payload: Payload::Nothing, ok: true };
        }
        if trimmed.trim().is_empty() && self.sql_buffer.is_empty() {
            return Outcome { echo: String::new(), text: String::new(), payload: Payload::Nothing, ok: true };
        }
        let mut prefix = String::new();
        if is_dot && !self.sql_buffer.is_empty() {
            prefix = format!("note: discarded incomplete statement: {}\n", first_line(&self.sql_buffer));
            self.sql_buffer.clear();
        }
        if !is_dot {
            if !self.sql_buffer.is_empty() {
                self.sql_buffer.push('\n');
            }
            self.sql_buffer.push_str(trimmed);
            if !self.sql_buffer.trim_end().ends_with(';') {
                return Outcome {
                    echo: trimmed.to_string(),
                    text: String::new(),
                    payload: Payload::Continue,
                    ok: true,
                };
            }
            let sql = std::mem::take(&mut self.sql_buffer);
            if is_create_table(&sql) {
                let mut o = match self.create_target(&sql) {
                    Ok(o) => o,
                    Err(e) => Outcome::error(&sql, format!("{e:#}")),
                };
                o.echo = sql;
                return o;
            }
            // Any other completed statement is "another line in between"
            // for a pending DDL overwrite, exactly as it is for `.accept`.
            self.pending_ddl = None;
            let mut o = match self.run_sql(&sql, progress).await {
                Ok(o) => o,
                Err(e) => Outcome::error(&sql, format!("{e:#}")),
            };
            o.echo = sql;
            return o;
        }
        let cmd = match dot_parsed.expect("is_dot implies dot_parsed is Some") {
            Ok(c) => c,
            Err(e) => {
                // The buffer is already gone by here (a dot-line discards
                // it whether or not it parses), so this path owes the same
                // note the success path prints — otherwise a typo'd
                // dot-command is the one way to lose buffered SQL in
                // silence.
                let mut o = Outcome::error(trimmed, e.to_string());
                o.text = prefix + &o.text;
                return o;
            }
        };
        let echo = trimmed.to_string();
        let mut o = match self.dispatch(cmd, progress).await {
            Ok(mut o) => {
                if o.echo.is_empty() {
                    o.echo = echo;
                }
                o
            }
            Err(e) => Outcome::error(&echo, format!("{e:#}")),
        };
        if !prefix.is_empty() {
            o.text = prefix + &o.text;
        }
        o
    }

    /// Whether a SQL statement is buffered, waiting for a `;`.
    pub fn sql_pending(&self) -> bool {
        !self.sql_buffer.is_empty()
    }

    /// Abandon a pending SQL statement (Ctrl-C at the `   -> ` continuation
    /// prompt, in the interactive frontend) without running it, returning
    /// the discarded text so the caller can print the same
    /// "note: discarded incomplete statement" line `run` prints when a
    /// dot-command interrupts a buffered statement. `None` when nothing was
    /// pending.
    pub fn discard_pending(&mut self) -> Option<String> {
        if self.sql_buffer.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.sql_buffer))
        }
    }

    /// Run one complete SQL statement (already `;`-terminated) and format
    /// its result — to `.output`'s route if one is active, to the screen
    /// otherwise. Each statement builds its own query context (see the
    /// design doc §4): a `.sniff --force` or a rewritten export between two
    /// statements must not serve a `MemTable` built from the old spec.
    /// A typed `CREATE TABLE` is a target declaration, not a query —
    /// DataFusion cannot execute one anyway ("Unsupported SQL statement"),
    /// and the console is a SQL prompt in a tool whose whole design is that
    /// a dataset is declared as SQL DDL. So the statement goes through the
    /// target layer's own parser (its errors, not DataFusion's) and is
    /// written *verbatim* — the human's literal, comments and layout kept —
    /// as `<table>.tdy.sql` beside the data. Overwriting an existing target
    /// walks the console's two-step grammar: refused with instructions, and
    /// performed only when the same statement is repeated (`pending_ddl`),
    /// exactly as `.accept` asks twice.
    fn create_target(&mut self, sql: &str) -> Result<Outcome> {
        let pending = self.pending_ddl.take();
        let target = crate::target::Target::parse(sql)?;
        // The table's name becomes a file name; a quoted name can carry
        // path syntax the file system would act on.
        if target.name.contains(['/', '\\']) || target.name.contains("..") {
            bail!("table name {:?} cannot name a file — rename the table", target.name);
        }
        let file = format!("{}.tdy.sql", target.name);
        let path = self.resolve_new(&file)?;
        let exists = path.exists();
        if exists {
            let same = pending.as_ref().is_some_and(|(p, s)| *p == path && s == sql.trim());
            if !same {
                self.pending_ddl = Some((path, sql.trim().to_string()));
                let text = format!(
                    "{file} already exists — repeat the statement (↑ recalls it) to overwrite it, or `.edit {file}`\n"
                );
                return Ok(Outcome { echo: String::new(), text, payload: Payload::Nothing, ok: true });
            }
        }
        let mut contents = sql.trim_end().to_string();
        contents.push('\n');
        crate::fileio::atomic_write(&path, &contents)?;
        let verb = if exists { "rewrote" } else { "wrote" };
        let n = target.columns.len();
        let text =
            format!("{verb} {file} ({n} column(s)) — `.fit {file}` plans the pile onto it\n");
        Ok(Outcome { echo: String::new(), text, payload: Payload::Nothing, ok: true })
    }

    async fn run_sql(&mut self, sql: &str, progress: Option<&progress::Sink>) -> Result<Outcome> {
        // A relative `messy('2025-01.csv')` inside the SQL text has to mean
        // the file `.ls` and `.sniff` would mean — the one in *this
        // session's* directory — and it is reached by two different routes
        // that must agree on that. `Confinement` is the first: it joins a
        // relative reference onto `self.cwd` and then proves the result is
        // under `self.root`, in the table functions themselves, where the
        // file is opened. (Joining onto the root instead is what let a
        // same-named file at the root answer a query typed after `.cd sub`,
        // silently and with exit 0.) The second is
        // `provider::prepare_specs`'s pre-pass (sniffing, sidecar I/O),
        // which uses plain relative-path I/O — the same assumption the
        // plain CLI makes, that process cwd *is* the working directory — so
        // `RestoreCwd` (shared with `.draft`) points the process at the same
        // directory for the whole call, since the pre-pass and the query it
        // feeds are one `.await`.
        let (schema, batches) = {
            let _restore = RestoreCwd::to(&self.cwd).await?;
            let confine =
                crate::provider::Confinement::new(self.root.clone(), self.cwd.clone());
            crate::provider::run_query_confined_with(sql, &self.cfg, false, Some(confine), progress)
                .await?
        };
        let table = table_of(&schema, &batches, QUERY_ROWS_CAP);
        let text = match self.output.take() {
            Some((path, fmt)) => {
                crate::provider::write_output(&schema, &batches, fmt, Some(&path))?;
                format!("wrote {} row(s) to {}\n", table.total, self.display_rel(&path))
            }
            None => crate::provider::format_table(&batches)?,
        };
        Ok(Outcome { echo: String::new(), text, payload: Payload::Query(table), ok: true })
    }

    async fn dispatch(&mut self, cmd: Command, progress: Option<&progress::Sink>) -> Result<Outcome> {
        // Taken here, before `confine_command_paths` gets a chance to bail
        // on a bad path — a `.accept BADTARGET M` line still parses as
        // `Command::Accept`, so `run`'s own reset (see its doc comment)
        // deliberately preserves the marker for it, expecting the `Accept`
        // arm to settle whether it is really the same line repeated. If
        // that line then errors out of `confine_command_paths` before ever
        // reaching the arm, a stale step-one marker from a *different*
        // `.accept` would otherwise survive an unrelated failed attempt.
        // Taking it unconditionally here is a no-op for every other
        // command, since `run` already cleared it before calling `dispatch`
        // for anything that did not parse as `Command::Accept`.
        let pending_accept = self.pending_accept.take();
        // Confinement applies to every path a command names, whether or not
        // that command is implemented yet: a `.sniff` outside the root must
        // fail as "outside", not as "not implemented".
        self.confine_command_paths(&cmd)?;
        Ok(match cmd {
            Command::Help { command } => Outcome::ok(help_text(command.as_deref()), Payload::Nothing),
            Command::Quit => {
                self.quit = true;
                Outcome::ok(String::new(), Payload::Quit)
            }
            Command::Cd { dir } => {
                let p = self.resolve(&dir)?;
                if !p.is_dir() {
                    bail!("{dir}: not a directory");
                }
                self.cwd = p.canonicalize()?;
                // Relative paths inside SQL (`messy('2025-01.csv')`) resolve
                // against the process's directory; a console is one session
                // per process, so moving the process is the honest thing.
                // `CWD_LOCK` (see its doc comment) keeps this from racing
                // `.draft`'s own realignment in another `Session`.
                {
                    let _lock = CWD_LOCK.lock().await;
                    std::env::set_current_dir(&self.cwd)?;
                }
                Outcome::ok(format!("{}\n", self.display_rel(&self.cwd)), Payload::Nothing)
            }
            Command::Ls { dir } => {
                let p = match dir {
                    Some(d) => self.resolve(&d)?,
                    None => self.cwd.clone(),
                };
                let entries = list_dir(&p)?;
                Outcome::ok(render_listing(&entries), Payload::Listing(entries))
            }
            Command::Sniff { file, quick, force, no_llm, hint } => {
                let path = self.resolve(&file)?;
                let out = crate::commands::sniff_text(
                    &path,
                    &self.cfg,
                    crate::provider::SniffCli { hint: hint.as_deref(), force, no_llm, quick, json: false },
                )
                .await?;
                let method = method_label(&out.prepared.method);
                let summary = spec_summary(&out.spec, &method, out.prepared.confidence);
                let batch = crate::engine::preview(&out.spec, &path, self.cfg.limits, 10)?;
                let preview = table_of(&batch.schema(), std::slice::from_ref(&batch), 10);
                Outcome::ok(
                    out.text,
                    Payload::Sniffed { path, spec: summary, preview, kept_existing: out.kept_existing },
                )
            }
            Command::Validate { file, stamp } => {
                let path = self.resolve(&file)?;
                Outcome::ok(crate::commands::validate_text(&path, &self.cfg, stamp)?, Payload::Nothing)
            }
            Command::Show { file, sheet } => {
                let path = self.resolve(&file)?;
                let raw = raw_head(&path, self.cfg.limits, sheet.as_deref())?;
                // `sidecar::load` already tells `Fresh`/`Stale`/`Absent` apart
                // — carrying that through (rather than folding `Stale` into
                // the same `None` a never-sniffed file gets) is what lets the
                // workbench's `Context::File.stale` footer, and this
                // command's own text below, name the fix that actually
                // applies instead of a generic "not sniffed" that would just
                // report the same staleness back.
                let (spec, stale) = match crate::sidecar::load(&path)? {
                    crate::sidecar::SidecarStatus::Fresh(sc) => (
                        Some(spec_summary(&sc.spec, &method_label(&sc.provenance.method), sc.spec.confidence)),
                        false,
                    ),
                    crate::sidecar::SidecarStatus::Stale(_) => (None, true),
                    crate::sidecar::SidecarStatus::Absent => (None, false),
                };
                let text = render_shown(&file, &raw, spec.as_ref(), stale);
                Outcome::ok(text, Payload::Shown { path, raw, spec, stale })
            }
            Command::Profile { file, sheet, rows, range, column, head, pointer } => {
                let (path, ref_sheet, region) = self.resolve_member(&file)?;
                let req = crate::profile::Request { sheet, rows, range, head, pointer };
                let mut p = crate::profile::profile_member(&path, ref_sheet, region, &req, self.cfg.limits)?;
                p.path = file.clone();
                let text = crate::commands::profile_text(&file, &p, column.as_deref())?;
                Outcome::ok(text, Payload::Profile(p))
            }
            Command::Draft { files, to, records } => {
                let opts = crate::draft::DraftOpts { records };
                let paths = self.expand(&files)?;
                // The line as actually run: globs and defaults expanded
                // (design §4) — the file list root-relative and quoted the
                // way the console's own tokenizer reads it back, with
                // `--to` appended when given.
                let echo = format!(
                    ".draft {}{}",
                    paths.iter().map(|p| quote_rel(&self.display_rel(p))).collect::<Vec<_>>().join(" "),
                    to.as_ref().map(|t| format!(" --to {t}")).unwrap_or_default()
                ) + if records { " --records" } else { "" };
                // `draft_target` falls back to naming the table `dataset`
                // only when the first file it is handed carries no
                // directory component (see `table_name` in `draft.rs`) —
                // exactly how `tdy draft` is normally invoked: cd into the
                // pile, then a shell-expanded glob with no path prefix. The
                // console always resolves to an absolute path, so it
                // reproduces that shape itself, aligning the process's
                // actual directory to `self.cwd` for the call — the same
                // thing `.cd` does permanently, on the same reasoning that a
                // console owns the process it runs in (see `Command::Cd`).
                let rel: Vec<PathBuf> = paths
                    .iter()
                    .map(|p| p.strip_prefix(&self.cwd).map(Path::to_path_buf).unwrap_or_else(|_| p.clone()))
                    .collect();
                // Where the target lands, resolved before drafting: its
                // `files` globs are relative to *that* directory, since a
                // target resolves them beside itself. Drafting them relative
                // to cwd wrote `data/*.csv` into `sub/t.tdy.sql`, which then
                // matched nothing.
                let dest = match &to {
                    Some(t) => {
                        let dest = self.resolve_new(t)?;
                        if dest.exists() {
                            bail!("{t} exists; choose another name or remove it first");
                        }
                        Some(dest)
                    }
                    None => None,
                };
                let elsewhere = dest.as_ref().and_then(|d| d.parent()).filter(|p| *p != self.cwd.as_path());
                let ddl = match elsewhere {
                    Some(base) => crate::draft::draft_target_opts(&paths, Some(base), self.cfg.limits, opts)?,
                    None => {
                        // `RestoreCwd` (see its doc comment) keeps this
                        // realignment from racing `.cd`'s own, permanent one
                        // in another `Session`, held across the flip, the
                        // call, and the restore.
                        let _restore = RestoreCwd::to(&self.cwd).await?;
                        crate::draft::draft_target_with(&rel, self.cfg.limits, opts)?
                    }
                };
                let wrote = match dest {
                    Some(dest) => {
                        crate::fileio::atomic_write(&dest, &ddl)?;
                        Some(dest)
                    }
                    None => None,
                };
                let text = match &wrote {
                    Some(p) => format!("wrote {}\n", self.display_rel(p)),
                    None => ddl.clone(),
                };
                Outcome { echo, text, payload: Payload::Drafted { ddl, wrote }, ok: true }
            }
            Command::Fit { file: Some(_), prune_sidecars: true, .. } => {
                bail!("--prune-sidecars applies to a whole pile; drop the FILE to fit every member")
            }
            Command::Fit { target, file: Some(file), dry_run, propose, .. } => {
                let (t, f) = (self.resolve(&target)?, self.resolve(&file)?);
                let out =
                    crate::commands::fit_one_text(&t, &f, &self.cfg, dry_run, propose, progress).await?;
                let mut text = out.text;
                if !out.ok {
                    let msg = if out.gaps {
                        "no plan reaches the declared schema".to_string()
                    } else {
                        format!("could not fit {file}")
                    };
                    writeln!(text, "Error: {msg}")?;
                }
                Outcome { echo: String::new(), text, payload: Payload::Nothing, ok: out.ok }
            }
            Command::Fit { target, file: None, dry_run, propose, prune_sidecars } => {
                let t = self.resolve(&target)?;
                let opts = PileFit { dry_run, propose, prune_sidecars };
                self.fit_pile(&t, &[], opts, progress).await?
            }
            Command::Check { target, against } => {
                let t = self.resolve(&target)?;
                // No shell is in front of this console (design §3): a glob
                // in `--against` must be expanded here, the same way
                // `confine_command_paths` already expands it to check
                // confinement, or `.check t.tdy.sql --against 2025-*.csv`
                // would pass that pre-check and then fail `check_text` as a
                // literal file named `2025-*.csv`.
                let files = self.expand(&against)?;
                let out = crate::commands::check_text(&t, &files, self.cfg.limits)?;
                let mut text = out.text;
                if !out.ok {
                    writeln!(text, "Error: {} file(s) do not produce the declared schema", out.bad)?;
                }
                Outcome { echo: String::new(), text, payload: Payload::Nothing, ok: out.ok }
            }
            Command::Schema => Outcome::ok(
                format!("{}\n", serde_json::to_string_pretty(&crate::spec::ParseSpec::json_schema())?),
                Payload::Nothing,
            ),
            Command::ConfigInit => {
                let path = crate::config::config_file_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "~/.config/tdy/config.toml".into());
                Outcome::ok(
                    format!("# write this to {path}\n\n{}\n", crate::config::SAMPLE_CONFIG),
                    Payload::Nothing,
                )
            }
            Command::Edit { file } => {
                let p = self.resolve(&file)?;
                Outcome::ok(String::new(), Payload::Edit(p))
            }
            Command::Output { file: None, .. } => {
                self.output = None;
                Outcome::ok("next result -> screen\n".into(), Payload::Nothing)
            }
            Command::Output { file: Some(f), format, force } => {
                // `resolve_new`, not `resolve`: the file need not exist yet
                // (see its doc comment, which names `.output` explicitly).
                let path = self.resolve_new(&f)?;
                if path.exists() && !force {
                    bail!("{f} exists; --force to overwrite");
                }
                let fmt = match format {
                    Some(x) => crate::provider::OutputFormat::parse(&x)?,
                    None => crate::provider::OutputFormat::for_output_path(&path)?,
                };
                self.output = Some((path, fmt));
                Outcome::ok(format!("next result -> {f}\n"), Payload::Nothing)
            }
            Command::Accept { target, member } => {
                // `pending_accept` was already taken at the top of
                // `dispatch`, before `confine_command_paths` could bail on
                // a bad target — see that comment. So every failure path
                // below (an unresolvable target, a member outside root, no
                // fresh sidecar, nothing to review) has already consumed
                // any stale marker; only the successful step-one tail below
                // sets it again.
                let pending = pending_accept;
                let t = self.resolve(&target)?;
                let same = pending.as_ref().map(|(pt, pm)| pt == &t && pm == &member).unwrap_or(false);
                if same {
                    // Step two: the same line, run again, is the only path
                    // to `accepted == true`. It names the member exactly as
                    // step one did, and `fit_pile` resolves it against the
                    // members it has just expanded — so nothing here needs
                    // the lock, which step one already proved it can do
                    // without.
                    let mut o = self.fit_pile(&t, &[PathBuf::from(&member)], PileFit::default(), progress).await?;
                    o.text = format!("accepted {member}\n\n{}", o.text);
                    return Ok(o);
                }
                // A typed member is resolved against what exists: the lock if
                // there is one, and the sidecars on disk either way. No lock
                // is the ordinary state after any gap in the pile — and that
                // is exactly when a review is waiting to be answered, so
                // resolving against the lock alone read `book.xlsx#Q1` as a
                // file of that name and failed with "does not exist".
                let dir = crate::lockfile::target_dir(&t);
                let lock = crate::lockfile::Lock::load(&t)?;
                let exists = |m: &crate::member::MemberRef| {
                    if lock.as_ref().is_some_and(|l| l.member(&m.path, m.sheet.as_deref(), m.region).is_some()) {
                        return true;
                    }
                    // Both halves matter: `2025.xlsx#Q1.tdy.toml` is a sidecar
                    // whether it is read as sheet Q1 of `2025.xlsx` or as a
                    // file literally called `2025.xlsx#Q1`, and only the first
                    // has a data file beside it. And the sidecar has to say
                    // which member it is *about*, not merely be at that path:
                    // `report.csv#2.tdy.toml` is the region-2 path and the
                    // sheet-"2" path alike, so mere existence made every
                    // region member ambiguous with itself.
                    let f = dir.join(&m.path);
                    f.is_file() && crate::sidecar::declares_member(&f, m.sheet.as_deref(), m.region)
                };
                // Named as lock members are — relative to the target, an
                // absolute path included — before it is resolved, exactly
                // as `fit_pile` names a `--accept`.
                let named = crate::member::relative_to_target(&member, &dir);
                let mref = match crate::member::MemberRef::resolve(&named, exists) {
                    Ok(Some(m)) => m,
                    Ok(None) => crate::member::MemberRef::file(named),
                    Err(several) => bail!(
                        "{member} could mean {} — name the file and the sheet unambiguously",
                        crate::member::MemberRef::names(&several)
                    ),
                };
                // The member's path is named relative to the target's own
                // directory (what the pile report and `fit_pile`'s `accept`
                // both use), not resolved against `self.cwd` the way a plain
                // file argument would be — confined the same way `resolve`
                // is, and with the same error preserved (a typo is "does not
                // exist", not "outside").
                let member_path = crate::fileio::confine(&dir.join(&mref.path), &self.root)
                    .with_context(|| member.clone())?;
                // Step one: evidence only, nothing written. The plan is the
                // member's sidecar, or the one the lock holds for it.
                let plans = crate::plans::Plans::new(&t, lock.as_ref());
                let plan = match plans.plan_for(&member_path, &mref)? {
                    Some(p) if p.is_fresh(&member_path)? => p,
                    Some(p) if p.in_lock() => {
                        bail!("{member} has changed since its plan was recorded in the lock; run `.fit {target}` first")
                    }
                    _ => bail!("{member} has no fresh sidecar; run `.fit {target}` first"),
                };
                // A reason can live in the spec (a shift, a constant, a
                // model's frame) or in the lock alone (a pile-level fact,
                // such as a member out of scale with its siblings). Both
                // are what a person is asked to accept.
                // Less what the target's own declarations authorise, as
                // `fit` computes it; a target that no longer parses asks
                // the plain question.
                let mut reasons = match crate::target::Target::load(&t) {
                    Ok(decl) => crate::fit::review_reasons_of(
                        &plan.spec,
                        &decl,
                        matches!(plan.method, crate::spec::InferenceMethod::Manual),
                    ),
                    Err(_) => crate::fit::review_reasons(&plan.spec),
                };
                if let Some(r) = lock.as_ref().and_then(|l| l.member(&mref.path, mref.sheet.as_deref(), mref.region)).and_then(|m| m.review.clone()) {
                    for part in r.split("; ") {
                        if !reasons.iter().any(|x| x == part) {
                            reasons.push(part.to_string());
                        }
                    }
                }
                if reasons.is_empty() {
                    bail!("nothing to accept: {member} has no judgement waiting on review");
                }
                let model_framed = matches!(plan.method, crate::spec::InferenceMethod::Llm);
                let rows =
                    crate::evidence::for_spec(&plan.spec, &member_path, self.cfg.limits, &reasons.join("; "), model_framed)?;
                let mut text = format!("evidence for {member} (nothing written):\n");
                if let Some(id) = plan.lock_id() {
                    let _ = writeln!(text, "  plan: held in the lock (spec {})", crate::plans::short_id(id));
                }
                for r in &reasons {
                    let _ = writeln!(text, "  review: {r}");
                }
                text.push_str(&render_evidence(&rows));
                let _ = writeln!(text, "\nrun `.accept {target} {member}` again to accept");
                self.pending_accept = Some((t.clone(), member.clone()));
                Outcome::ok(text, Payload::Evidence { target: t, member, rows })
            }
            other => bail!("`{}` is not implemented yet", describe_command(&other)),
        })
    }

    /// Shared by `.draft --to`, `.fit`'s pile path, and (Task 9) `.accept`'s
    /// second step: fits every member the target's globs match and writes
    /// the lock only if all of them fit, rendering the same text `tdy fit`
    /// prints — with the same failure sentence appended when the pile does
    /// not fully fit, since a partial lock is refused either way.
    async fn fit_pile(
        &mut self,
        target: &Path,
        accept: &[PathBuf],
        opts: PileFit,
        progress: Option<&progress::Sink>,
    ) -> Result<Outcome> {
        let PileFit { dry_run, propose, prune_sidecars } = opts;
        let r = crate::report::fit_pile(
            target,
            &self.cfg,
            crate::report::FitOpts {
                dry_run,
                accept,
                propose,
                progress: progress.cloned(),
                root: Some(&self.root),
                prune_sidecars,
            },
        )
        .await?;
        let mut text = crate::report::render_pile_text(&r);
        let ok = r.failed == 0;
        if !ok {
            writeln!(
                text,
                "Error: {} file(s) cannot reach the declared schema; no lock written. \
                 Fix them, exclude them, or widen the target.",
                r.failed
            )?;
        }
        Ok(Outcome { echo: String::new(), text, payload: Payload::Fitted(r), ok })
    }

    /// Resolve (or expand) every path-shaped argument a command carries,
    /// discarding nothing — this is called before dispatch decides whether
    /// the command is even implemented, so a path outside the root is
    /// always refused as "outside" rather than swallowed by "not
    /// implemented yet". Output-only paths (`.draft --to`, `.output`) are
    /// not checked here: they need not exist yet, and the command that
    /// writes them is responsible for confining the directory it writes
    /// into.
    fn confine_command_paths(&self, cmd: &Command) -> Result<()> {
        match cmd {
            Command::Profile { file, .. } => {
                self.resolve_member(file)?;
            }
            Command::Sniff { file, .. }
            | Command::Validate { file, .. }
            | Command::Show { file, .. }
            | Command::Edit { file } => {
                self.resolve(file)?;
            }
            Command::Draft { files, .. } => {
                self.expand(files)?;
            }
            Command::Fit { target, file, .. } => {
                self.resolve(target)?;
                if let Some(f) = file {
                    self.resolve(f)?;
                }
            }
            Command::Check { target, against } => {
                self.resolve(target)?;
                if !against.is_empty() {
                    self.expand(against)?;
                }
            }
            Command::Accept { target, .. } => {
                self.resolve(target)?;
            }
            Command::Cd { .. }
            | Command::Ls { .. }
            | Command::Output { .. }
            | Command::Schema
            | Command::ConfigInit
            | Command::Help { .. }
            | Command::Abort
            | Command::Quit
            | Command::Sql(_) => {}
        }
        Ok(())
    }

    /// Root-relative display of a path, "." for the root itself.
    fn display_rel(&self, p: &Path) -> String {
        match p.strip_prefix(&self.root) {
            Ok(r) if r.as_os_str().is_empty() => ".".into(),
            Ok(r) => r.display().to_string(),
            Err(_) => p.display().to_string(),
        }
    }
}

impl Outcome {
    fn ok(text: String, payload: Payload) -> Outcome {
        Outcome { echo: String::new(), text, payload, ok: true }
    }
    fn error(echo: &str, message: String) -> Outcome {
        Outcome {
            echo: echo.to_string(),
            text: format!("Error: {message}\n"),
            payload: Payload::Error { message },
            ok: false,
        }
    }
}

/// `.fit`'s switches for a whole pile; `Default` is a plain fit.
#[derive(Default, Clone, Copy)]
struct PileFit {
    dry_run: bool,
    propose: bool,
    prune_sidecars: bool,
}

fn describe_command(c: &Command) -> String {
    format!("{c:?}")
}

/// How many rows a bare SQL result carries in its `Table` payload; the text
/// (screen or `.output`) always reflects the whole result, this only bounds
/// what a frontend holds in memory to render it.
const QUERY_ROWS_CAP: usize = 500;

/// The first line of a buffered SQL statement, for the "discarded" note —
/// naming the whole thing would dump arbitrarily long SQL into a one-line
/// message.
fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

/// Quote a root-relative path the way the console's own tokenizer expects
/// to read it back, so it round-trips through `.draft`'s echo — spec §4
/// wants `Outcome.echo` to be the line as actually run, globs and defaults
/// expanded.
///
/// The case this exists for is whitespace, and `Debug`'s double quotes are
/// exactly what `tokenize` strips back off. It is not a general shell
/// Quote a relative path as the console's tokenizer expects to read it back.
///
/// The console's tokenizer has no escape character (a `\` inside quotes
/// is a literal `\`), so a file name containing a `"` or a `\` echoes as
/// something that would not tokenize back to itself. Nothing depends on
/// that round trip — the echo is display — and adding escapes here without
/// adding them to `tokenize` would only move the disagreement.
///
/// Shared with the workbench (tdy-tui).
pub fn quote_rel(s: &str) -> String {
    if s.chars().any(char::is_whitespace) { format!("{s:?}") } else { s.to_string() }
}

/// Which files the browser and `.ls` treat as data (by extension).
pub fn is_data_file(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "csv" | "tsv" | "txt" | "log" | "json" | "ndjson" | "jsonl" | "xlsx" | "xlsm" | "xls" | "xlsb" | "ods"
    )
}
pub fn is_target(name: &str) -> bool {
    name.ends_with(".tdy.sql")
}

/// Directory listing the way the browser shows it: dirs first, then files,
/// each sorted; companions folded into their owner's status.
pub fn list_dir(dir: &Path) -> Result<Vec<Entry>> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut names: Vec<(String, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with('.') {
            names.push((name, e.path()));
        }
    }
    let companions = Companions::of(&names);
    for (name, path) in names {
        if path.is_dir() {
            dirs.push(Entry { name: format!("{name}/"), kind: EntryKind::Dir, status: EntryStatus::None });
        } else if is_target(&name) {
            let status = target_status(&path, companions.lock_of(&name));
            files.push(Entry { name, kind: EntryKind::Target, status });
        } else if is_data_file(&name) && !name.ends_with(".tdy.toml") {
            let status = file_status(&path, &name, &companions);
            files.push(Entry { name, kind: EntryKind::File, status });
        }
    }
    dirs.sort_by(|a, b| a.name.cmp(&b.name));
    files.sort_by(|a, b| a.name.cmp(&b.name));
    dirs.extend(files);
    Ok(dirs)
}

/// What one directory listing knows about the files beside each data file,
/// read once: which names have a sidecar, which have sheet or region
/// sidecars, and which plans the locks of the targets here hold. A
/// directory of 7,443 lock-held members used to cost two directory scans
/// per file, looking for sidecars that do not exist.
struct Companions {
    sidecars: std::collections::HashSet<String>,
    /// Names with at least one `<name>#….tdy.toml` beside them.
    split: std::collections::HashSet<String>,
    /// Each target's lock, by the target's file name.
    locks: HashMap<String, crate::lockfile::Lock>,
    /// Lock-held members of files in this directory, by file name: each
    /// member's (sheet, region, recorded blake3, recorded bytes).
    held: HashMap<String, Vec<HeldHere>>,
}

type HeldHere = (Option<String>, Option<u32>, String, u64);

impl Companions {
    fn of(names: &[(String, PathBuf)]) -> Companions {
        let mut c = Companions {
            sidecars: Default::default(),
            split: Default::default(),
            locks: HashMap::new(),
            held: HashMap::new(),
        };
        for (name, path) in names {
            if let Some(stem) = name.strip_suffix(".tdy.toml") {
                c.sidecars.insert(stem.to_string());
                for (i, _) in stem.match_indices('#') {
                    c.split.insert(stem[..i].to_string());
                }
            } else if is_target(name) {
                if let Ok(Some(lock)) = crate::lockfile::Lock::load(path) {
                    for m in lock.members.iter().filter(|m| m.spec.is_some() && !m.path.contains('/')) {
                        c.held.entry(m.path.clone()).or_default().push((
                            m.sheet.clone(),
                            m.region,
                            m.blake3.clone(),
                            m.bytes,
                        ));
                    }
                    c.locks.insert(name.clone(), lock);
                }
            }
        }
        c
    }

    fn lock_of(&self, target: &str) -> Option<&crate::lockfile::Lock> {
        self.locks.get(target)
    }
}

fn file_status(path: &Path, name: &str, companions: &Companions) -> EntryStatus {
    use crate::sidecar::SidecarStatus;
    if !companions.sidecars.contains(name) {
        if let Some(held) = companions.held.get(name) {
            if !companions.split.contains(name) {
                return held_status(path, held);
            }
        } else if !companions.split.contains(name) {
            return EntryStatus::None;
        }
    }
    match crate::sidecar::load(path) {
        Ok(SidecarStatus::Fresh(sc)) => {
            EntryStatus::Sniffed { confidence: sc.spec.confidence, method: method_label(&sc.provenance.method) }
        }
        Ok(SidecarStatus::Stale(_)) => EntryStatus::Stale,
        // No plain sidecar: a workbook expanded into sheet members has its
        // specs beside it under `<file>#<sheet>.tdy.toml`, and listing it as
        // unsniffed while they sit there is a wrong answer. Every one must
        // be fresh; the file's hash covers them all, so one stale is all
        // stale. A file split into stacked regions is the same situation
        // one level down, under `<file>#<N>.tdy.toml` — `sheet_sidecars`
        // never returns those (a region ordinal is not a sheet name), so
        // the two cases cannot be confused for each other.
        Ok(SidecarStatus::Absent) => {
            let sheets = crate::sidecar::sheet_sidecars(path);
            if !sheets.is_empty() {
                let all_fresh = sheets.iter().all(|s| sheet_is_fresh(path, s));
                return if all_fresh { EntryStatus::Sheets(sheets.len()) } else { EntryStatus::Stale };
            }
            let regions = crate::sidecar::region_sidecars(path, None);
            if regions.is_empty() {
                return EntryStatus::None;
            }
            let all_fresh = regions
                .iter()
                .all(|r| matches!(crate::sidecar::load_member(path, None, Some(*r)), Ok(SidecarStatus::Fresh(_))));
            if all_fresh { EntryStatus::Regions(regions.len()) } else { EntryStatus::Stale }
        }
        Err(_) => EntryStatus::Stale, // unreadable sidecar: not something a query would use
    }
}

/// A file whose members' plans a lock holds: fresh when the bytes on disk
/// are the ones every member was planned against.
fn held_status(path: &Path, held: &[HeldHere]) -> EntryStatus {
    let Ok((blake3, bytes)) = crate::sidecar::hash_file(path) else { return EntryStatus::Stale };
    if held.iter().any(|(_, _, b, n)| *b != blake3 || *n != bytes) {
        return EntryStatus::Stale;
    }
    let sheets: std::collections::BTreeSet<&str> = held.iter().filter_map(|(s, _, _, _)| s.as_deref()).collect();
    if !sheets.is_empty() {
        EntryStatus::Sheets(sheets.len())
    } else if held.iter().any(|(_, r, _, _)| r.is_some()) {
        EntryStatus::Regions(held.len())
    } else {
        EntryStatus::InLock
    }
}

/// Is this sheet's own plan fresh — its plain sheet sidecar
/// (`book.xlsx#Q1.tdy.toml`), or, when that is absent because the sheet was
/// itself split into stacked regions, every one of its region sidecars
/// (`book.xlsx#Q1#1.tdy.toml`, `book.xlsx#Q1#2.tdy.toml`, ...)?
fn sheet_is_fresh(path: &Path, sheet: &str) -> bool {
    use crate::sidecar::SidecarStatus;
    match crate::sidecar::load_member(path, Some(sheet), None) {
        Ok(SidecarStatus::Fresh(_)) => true,
        Ok(SidecarStatus::Absent) => {
            let regions = crate::sidecar::region_sidecars(path, Some(sheet));
            !regions.is_empty()
                && regions.iter().all(|r| {
                    matches!(
                        crate::sidecar::load_member(path, Some(sheet), Some(*r)),
                        Ok(SidecarStatus::Fresh(_))
                    )
                })
        }
        _ => false,
    }
}

/// The sidecar's `InferenceMethod` as the lowercase word its TOML uses
/// (`heuristic`/`llm`/`manual`) — `Debug` would print the Rust identifier
/// casing instead.
///
/// This uses the serde-derived implementation, which tracks `InferenceMethod`'s
/// serde attributes automatically and must not be hand-written.
///
/// Shared with the workbench (tdy-tui).
pub fn method_label(m: &crate::spec::InferenceMethod) -> String {
    serde_json::to_string(m).unwrap_or_default().trim_matches('"').to_string()
}

fn target_status(path: &Path, lock: Option<&crate::lockfile::Lock>) -> EntryStatus {
    let Ok(target) = crate::target::Target::load(path) else { return EntryStatus::NoLock };
    match lock {
        Some(lock) => match crate::lockfile::drift(lock, &target, path) {
            Ok(d) if d.is_empty() => EntryStatus::Locked,
            Ok(d) => EntryStatus::Drift(d.len()),
            Err(_) => EntryStatus::Drift(1),
        },
        _ => EntryStatus::NoLock,
    }
}

/// The `.ls` text: `"name  status"` per line, aligned.
pub fn render_listing(entries: &[Entry]) -> String {
    let width = entries.iter().map(|e| e.name.chars().count()).max().unwrap_or(0);
    let mut s = String::new();
    for e in entries {
        let status = match &e.status {
            EntryStatus::None => String::new(),
            EntryStatus::Sniffed { confidence: Some(c), method } => format!("sniffed {c:.2} ({method})"),
            EntryStatus::Sniffed { confidence: None, method } => format!("sniffed ({method})"),
            EntryStatus::Stale => "stale".into(),
            EntryStatus::NoLock => "target, no lock".into(),
            EntryStatus::Locked => "target, locked".into(),
            EntryStatus::Drift(n) => format!("target, drift ({n})"),
            EntryStatus::Sheets(n) => format!("sheet specs ({n})"),
            EntryStatus::Regions(n) => format!("region specs ({n})"),
            EntryStatus::InLock => "plan in the lock".into(),
        };
        let _ = writeln!(s, "{:<width$}  {status}", e.name, width = width);
    }
    s
}

/// A rendered `ParseSpec`, for `.sniff` and `.show`'s payload and text.
pub fn spec_summary(spec: &crate::spec::ParseSpec, method: &str, confidence: Option<f32>) -> SpecSummary {
    SpecSummary {
        method: method.to_string(),
        confidence,
        extraction: serde_json::to_string(&spec.extraction).unwrap_or_default(),
        transforms: spec.transforms.iter().map(|t| serde_json::to_string(t).unwrap_or_default()).collect(),
        columns: spec
            .columns
            .iter()
            .map(|c| (c.name.clone(), c.source_name().to_string(), crate::commands::describe_dtype(&c.dtype)))
            .collect(),
        notes: spec.notes.clone(),
    }
}

/// A batch of results as text-table rows, capped at `cap` rows (`total` and
/// `truncated` still reflect the whole result).
pub fn table_of(
    schema: &datafusion::arrow::datatypes::Schema,
    batches: &[datafusion::arrow::record_batch::RecordBatch],
    cap: usize,
) -> Table {
    use datafusion::arrow::util::display::array_value_to_string;
    let total: usize = batches.iter().map(|b| b.num_rows()).sum();
    let mut rows = Vec::new();
    'outer: for b in batches {
        for i in 0..b.num_rows() {
            if rows.len() >= cap {
                break 'outer;
            }
            rows.push(
                (0..b.num_columns())
                    .map(|c| {
                        let col = b.column(c);
                        if col.is_null(i) { String::new() } else { array_value_to_string(col, i).unwrap_or_default() }
                    })
                    .collect(),
            );
        }
    }
    Table {
        columns: schema.fields().iter().map(|f| f.name().clone()).collect(),
        types: schema.fields().iter().map(|f| f.data_type().to_string()).collect(),
        truncated: total > rows.len(),
        rows,
        total,
    }
}

const HEAD_BYTES: usize = 16 * 1024;
const HEAD_LINES: usize = 40;
const WORKBOOK_EXT: [&str; 5] = ["xlsx", "xlsm", "xls", "xlsb", "ods"];

/// The raw head of a file, for `.show` — what tdy sees before any spec is
/// applied. Workbooks report per-sheet shape instead of lines (a sheet has
/// no single "head" worth printing).
pub fn raw_head(path: &Path, limits: crate::config::Limits, sheet: Option<&str>) -> Result<RawHead> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if WORKBOOK_EXT.contains(&ext.as_str()) {
        let sheets: Vec<(String, usize, usize)> = crate::engine::excel_sheet_shapes(path, limits)?
            .into_iter()
            .map(|s| (s.name, s.rows, s.cols))
            .collect();
        let chosen: Option<String> = match sheet {
            Some(want) => match sheets.iter().find(|(n, ..)| n == want) {
                Some((n, ..)) => Some(n.clone()),
                None => {
                    let names: Vec<String> =
                        sheets.iter().map(|(n, ..)| format!("{n:?}")).collect();
                    anyhow::bail!(
                        "no sheet {want:?} in {} — sheets: {}",
                        path.display(),
                        names.join(", ")
                    );
                }
            },
            None => sheets.first().map(|(n, ..)| n.clone()),
        };
        let mut lines = Vec::new();
        let mut grid = Vec::new();
        let mut grid_sheet = None;
        if let Some(name) = &chosen {
            match crate::engine::sheet_grid(path, name, limits, 20, 12) {
                Ok(g) => {
                    grid = g;
                    grid_sheet = Some(name.clone());
                }
                // Never render an unreadable sheet as an empty grid — say
                // so, and fall back to the shapes-only view.
                Err(e) => lines.push(format!("cannot read sheet {name:?}: {e:#}")),
            }
        }
        return Ok(RawHead { lines, truncated: false, sheets, grid, grid_sheet });
    }
    if let Some(want) = sheet {
        anyhow::bail!("--sheet {want:?} applies to workbooks; {} is not one", path.display());
    }
    use std::io::Read;
    let materialized = crate::fileio::materialize(path, limits.max_decompressed_bytes)?;
    let path: &Path = materialized.as_ref();
    let mut f = std::fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut buf = Vec::with_capacity(HEAD_BYTES);
    f.by_ref().take(HEAD_BYTES as u64).read_to_end(&mut buf)?;
    let more = f.metadata().map(|m| m.len() as usize > buf.len()).unwrap_or(false);
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    if more && !text.ends_with('\n') {
        lines.pop(); // a torn last line is not a line
    }
    let truncated = more || lines.len() > HEAD_LINES;
    lines.truncate(HEAD_LINES);
    Ok(RawHead { lines, truncated, sheets: Vec::new(), grid: Vec::new(), grid_sheet: None })
}

/// The `.show` text: the raw head (or sheet shapes), then the sidecar
/// summary if one exists.
fn render_shown(name: &str, raw: &RawHead, spec: Option<&SpecSummary>, stale: bool) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{name}:");
    if raw.sheets.is_empty() {
        for l in &raw.lines {
            let _ = writeln!(s, "  {l}");
        }
        if raw.truncated {
            let _ = writeln!(s, "  …");
        }
    } else {
        for (n, r, c) in &raw.sheets {
            let _ = writeln!(s, "  sheet {n:?}: {r} row(s) x {c} col(s)");
        }
        // An unreadable sheet degrades to the shapes-only view above, plus a
        // line saying so — never a silently empty grid.
        for l in &raw.lines {
            let _ = writeln!(s, "  {l}");
        }
        // Unlike the TUI's raw panel (`wb_ui::raw_head_lines`), console text
        // is not width-constrained, so cells print in full — a title cell
        // like "Muster AG — Umsatzübersicht" is exactly what `.show` exists
        // to surface verbatim. The grid is whichever sheet `grid_sheet`
        // names (the first by default, another when `--sheet` picked it),
        // and a workbook may list a dozen: say which one, or the rows below
        // read as the whole book.
        if let Some(n) = &raw.grid_sheet {
            let _ = writeln!(s, "  grid of sheet {n:?}:");
        }
        for row in &raw.grid {
            let _ = writeln!(s, "  {}", row.join(" | "));
        }
    }
    match spec {
        None if stale => {
            let _ = writeln!(s, "\nsidecar stale — `.sniff {name} --force` to re-infer");
        }
        None => {
            let _ = writeln!(s, "\nno sidecar — `.sniff {name}` to infer one");
        }
        Some(sp) => {
            let _ = writeln!(
                s,
                "\nsidecar ({} method, confidence {}):",
                sp.method,
                sp.confidence.map(|c| format!("{c:.2}")).unwrap_or_else(|| "n/a".into())
            );
            let _ = writeln!(s, "  extraction  {}", sp.extraction);
            for t in &sp.transforms {
                let _ = writeln!(s, "  transform   {t}");
            }
            for (n, src, ty) in &sp.columns {
                let _ = writeln!(s, "  {n:<16} <- {src:<24} {ty}");
            }
            for n in &sp.notes {
                let _ = writeln!(s, "  note: {n}");
            }
        }
    }
    s
}

/// The evidence `.accept`'s step one shows: what accepting each judgement
/// in `rows` would actually do, not merely why it is a judgement — see
/// `evidence::for_spec`'s doc comment on why restating the reason is not
/// enough.
pub fn render_evidence(rows: &[crate::evidence::Evidence]) -> String {
    use crate::evidence::Evidence;
    let mut s = String::new();
    for e in rows {
        let _ = writeln!(s, "\n  {}", e.headline());
        match e {
            Evidence::Shift { head, smallest, largest, .. } => {
                for p in head.iter().take(5) {
                    let _ = writeln!(s, "    row {:<6} {:>14}  ->  {}", p.row, p.raw, p.parsed);
                }
                if let Some(p) = smallest {
                    let _ = writeln!(s, "    smallest  row {:<6} {:>14}  ->  {}", p.row, p.raw, p.parsed);
                }
                if let Some(p) = largest {
                    let _ = writeln!(s, "    largest   row {:<6} {:>14}  ->  {}", p.row, p.raw, p.parsed);
                }
            }
            Evidence::Frame { header, head, .. } => {
                let _ = writeln!(s, "    header: {}", header.join(" | "));
                for r in head.iter().take(5) {
                    let _ = writeln!(s, "    {}", r.join(" | "));
                }
            }
            Evidence::Constant { .. } | Evidence::Unillustrated { .. } => {}
        }
    }
    s
}

/// Is this completed statement DDL for the console to intercept? First
/// meaningful token (skipping blank lines and `--` comments) is CREATE,
/// case-insensitive. Every CREATE lands in the target layer: DataFusion
/// cannot execute DDL, so routing a CREATE VIEW there too trades "not
/// implemented" for the target parser's precise "a target is exactly one
/// CREATE TABLE statement".
fn is_create_table(sql: &str) -> bool {
    for line in sql.lines() {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with("--") {
            continue;
        }
        return t.get(..6).is_some_and(|w| w.eq_ignore_ascii_case("CREATE"));
    }
    false
}

fn help_text(command: Option<&str>) -> String {
    const ALL: &str = "\
SQL runs as typed; end a statement with `;` (it may span lines).
A `CREATE TABLE name (…) WITH (…);` statement is a target declaration: it
is written to `name.tdy.sql` beside the data (repeat the statement to
overwrite an existing one). Everything else is a dot-command:

  .sniff FILE [--quick] [--force] [--no-llm] [--hint \"…\"]   infer the sidecar for one file
  .validate FILE [--stamp]                                  check a sidecar against its file
  .draft FILES… [--to NAME.tdy.sql] [--records]             draft a target from a pile
  .fit TARGET [FILE] [--dry-run] [--propose] [--prune-sidecars]   plan every member onto a target
  .check TARGET [--against FILE…]                           the CI gate
  .accept TARGET MEMBER                                     show the evidence; again to accept
  .output [FILE] [--format parquet|csv] [--force]           route the next result to a file
  .show FILE [--sheet NAME]  the raw head beside what the sidecar says
  .profile FILE [--sheet NAME] [--rows A-B | --range A1:C9] [--pointer /P] [--column NAME] [--head N]   what each column holds
  .abort              discard a half-typed SQL statement
  .ls [DIR]  .cd DIR  .edit FILE  .schema  .config init  .help [CMD]  .quit
";
    match command {
        None => ALL.to_string(),
        Some(c) => ALL
            .lines()
            .filter(|l| l.trim_start().starts_with(&format!(".{c}")))
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .trim_end()
            .to_string()
            + "\n",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_method_label() {
        assert_eq!(method_label(&crate::spec::InferenceMethod::Heuristic), "heuristic");
        assert_eq!(method_label(&crate::spec::InferenceMethod::Llm), "llm");
        assert_eq!(method_label(&crate::spec::InferenceMethod::Manual), "manual");
    }

    #[test]
    fn test_quote_rel() {
        // Plain name without whitespace should be unchanged
        assert_eq!(quote_rel("file.csv"), "file.csv");
        // Name with whitespace should be Debug-quoted
        assert_eq!(quote_rel("my file.csv"), "\"my file.csv\"");
    }
}
