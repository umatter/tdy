//! DataFusion integration.
//!
//! `messy('file.xlsx')` is a table function. Because
//! `TableFunctionImpl::call` is synchronous (it runs during SQL planning),
//! all potentially-slow, async work — LLM inference — happens in a
//! *pre-pass* over the query text that materializes sidecars on disk. The
//! UDTF then only ever loads a sidecar (or falls back to the synchronous
//! heuristic sniffer) and hands DataFusion an in-memory table.
//!
//! That split is also what `--frozen` hangs off: skip the pre-pass, require
//! fresh sidecars, touch no network — the reproducible CI mode.

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Context, Result};
use datafusion::arrow::datatypes::Schema;
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::catalog::{TableFunctionImpl, TableProvider};
use datafusion::common::ScalarValue;
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::catalog::streaming::StreamingTable;
use datafusion::physical_plan::streaming::PartitionStream;
use datafusion::datasource::MemTable;
use datafusion::execution::TaskContext;
use datafusion::physical_plan::stream::RecordBatchStreamAdapter;
use datafusion::physical_plan::SendableRecordBatchStream;
use datafusion::error::{DataFusionError, Result as DfResult};
use datafusion::prelude::{Expr, SessionConfig, SessionContext};

use crate::config::{Backend, Config, Limits};
use crate::engine;
use crate::infer;
use crate::sample;
use crate::sidecar::{self, ProvenanceInfo, SidecarStatus};
use crate::sniff;
use crate::spec::{InferenceMethod, ParseSpec};
use crate::sqlscan;
use crate::stream;

// ---------------------------------------------------------------------------
// The messy() table function
// ---------------------------------------------------------------------------

/// Where a query's relative file references are resolved from, and what
/// every reference must stay under.
///
/// The MCP server's two are the same directory; the console's are not — it
/// has a `.cd` that moves a working directory around inside a fixed root, and
/// a relative `messy('x.csv')` there has to mean the same `x.csv` that `.ls`
/// and `.sniff` mean. Resolving one against the working directory and the
/// other against the root gave the console two path universes and let SQL
/// read a same-named decoy at the root, quietly, with exit 0.
#[derive(Debug, Clone)]
pub struct Confinement {
    /// Every path the query names must resolve under this. Must be canonical.
    pub root: PathBuf,
    /// A relative reference joins onto this. Must itself be under `root`.
    pub base: PathBuf,
}

impl Confinement {
    /// Working directory = root: the MCP server, and every caller that used
    /// to pass a bare root.
    pub fn at_root(root: PathBuf) -> Confinement {
        Confinement { base: root.clone(), root }
    }

    /// A working directory somewhere inside `root` — the console after `.cd`.
    pub fn new(root: PathBuf, base: PathBuf) -> Confinement {
        Confinement { root, base }
    }

    fn resolve(&self, path: &Path) -> Result<PathBuf> {
        crate::fileio::confine_from(path, &self.base, &self.root)
    }
}

#[derive(Debug)]
pub struct MessyFunc {
    pub frozen: bool,
    pub limits: Limits,
    /// When set (the MCP server, the console), every path is proved to
    /// resolve under this confinement's root *here*, where the file is
    /// opened — not only in the pre-pass over the SQL text. The pre-pass and
    /// DataFusion parse the query independently, and a check that lives only
    /// on one side of that split is a check the other side can walk past.
    root: Option<Confinement>,
    /// One parse per file per query. A self-join over `messy('big.csv')`
    /// otherwise reads and parses the whole file once per reference.
    ///
    /// Holds whichever provider the file earned — a `MemTable` of parsed
    /// batches for a small one, a lazy `StreamingTable` for a large one, which
    /// caches only the resolved spec and re-reads on each scan.
    cache: Mutex<HashMap<PathBuf, Arc<dyn TableProvider>>>,
}

/// Above this many bytes, a streamable file is read lazily per scan instead
/// of being parsed into memory once and cached.
///
/// The trade is real in both directions. Below the threshold, materialising
/// wins: the file is parsed once however many times the query names it, so a
/// self-join costs one read. Above it, holding the whole typed table is the
/// thing that fails, and re-reading is cheap by comparison — a `count(*)` or
/// a filtered scan over a file larger than memory only works this way.
///
/// `TDY_LAZY_ABOVE_BYTES` overrides it: 0 forces every streamable file down
/// the lazy path, which is how the tests reach it without writing 64 MB.
const LAZY_ABOVE_BYTES: u64 = 64 * 1024 * 1024;

fn lazy_above_bytes() -> u64 {
    std::env::var("TDY_LAZY_ABOVE_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(LAZY_ABOVE_BYTES)
}

/// One partition of a spec applied to a file, produced on demand.
///
/// The parse is synchronous and CPU-bound, so it runs on a blocking task and
/// hands batches over a bounded channel; the bound is what makes this lazy
/// rather than merely deferred — the producer stops once two batches are
/// outstanding, so memory stays at O(batch) however large the file is.
#[derive(Debug)]
struct SpecPartition {
    spec: Arc<ParseSpec>,
    path: PathBuf,
    limits: Limits,
    schema: SchemaRef,
}

impl PartitionStream for SpecPartition {
    fn schema(&self) -> &SchemaRef {
        &self.schema
    }

    fn execute(&self, _ctx: Arc<TaskContext>) -> SendableRecordBatchStream {
        let (tx, rx) = tokio::sync::mpsc::channel::<DfResult<RecordBatch>>(2);
        let (spec, path, limits) = (self.spec.clone(), self.path.clone(), self.limits);
        let schema = self.schema.clone();

        tokio::task::spawn_blocking(move || {
            let send = |m: DfResult<RecordBatch>| tx.blocking_send(m).is_ok();
            let result = stream::execute_with(&spec, &path, limits, |b| {
                // A closed receiver means the query stopped caring (a LIMIT,
                // an error upstream). Ending the parse is the right response,
                // and not an error to report.
                if send(Ok(b)) {
                    Ok(())
                } else {
                    anyhow::bail!("__tdy_receiver_closed")
                }
            });
            if let Err(e) = result {
                let msg = format!("{e:#}");
                if !msg.contains("__tdy_receiver_closed") {
                    // Must reach the consumer: a parse error that vanished
                    // here would look like a short file, which is exactly the
                    // silent wrong answer this project exists to prevent.
                    send(Err(DataFusionError::External(
                        format!("executing parse spec for {}: {msg}", path.display()).into(),
                    )));
                }
            }
        });

        let body = futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        });
        Box::pin(RecordBatchStreamAdapter::new(schema, body))
    }
}

impl MessyFunc {
    pub fn new(frozen: bool, limits: Limits) -> Self {
        MessyFunc { frozen, limits, root: None, cache: Mutex::new(HashMap::new()) }
    }

    pub fn rooted(frozen: bool, limits: Limits, root: PathBuf) -> Self {
        Self::confined(frozen, limits, Confinement::at_root(root))
    }

    pub fn confined(frozen: bool, limits: Limits, c: Confinement) -> Self {
        MessyFunc { frozen, limits, root: Some(c), cache: Mutex::new(HashMap::new()) }
    }
}

impl TableFunctionImpl for MessyFunc {
    fn call(&self, args: &[Expr]) -> DfResult<Arc<dyn TableProvider>> {
        let path_str = literal_str(args.first()).ok_or_else(|| {
            DataFusionError::Plan(
                "messy() takes a file path string literal, e.g. messy('data.xlsx')".into(),
            )
        })?;
        // Optional second literal (a hint) is consumed by the pre-pass; the
        // planner just tolerates it here.
        let path = PathBuf::from(&path_str);
        // Confined mode: prove the resolved path is under the root, and then
        // read *that* path — checking one path and opening another is how a
        // symlink swapped between the two escapes. Done before the cache key
        // is taken, so the key names the file that will actually be read.
        let path = match &self.root {
            Some(c) => c
                .resolve(&path)
                .map_err(|e| DataFusionError::External(format!("{e:#}").into()))?,
            None => path,
        };
        // `./data/x.csv` and `data/x.csv` are one file and must be parsed once.
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());

        if let Some(hit) = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.get(&key).cloned())
        {
            return Ok(hit);
        }

        let spec = resolve_spec_sync(&path, self.frozen, self.limits)
            .map_err(|e| DataFusionError::External(format!("{e:#}").into()))?;
        let streamable = stream::enabled() && stream::can_stream(&spec);
        let big = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) >= lazy_above_bytes();

        let table: Arc<dyn TableProvider> = if streamable && big {
            // Lazy: the file is re-read on every scan and no batch outlives
            // its consumer, so peak memory is a function of the batch size
            // rather than of the file. This is the only way `count(*)` over a
            // file larger than memory can work at all.
            let schema: SchemaRef = Arc::new(
                engine::schema_of(&spec)
                    .with_context(|| format!("deriving the schema of {}", path.display()))
                    .map_err(|e| DataFusionError::External(format!("{e:#}").into()))?,
            );
            let part = Arc::new(SpecPartition {
                spec: Arc::new(spec),
                path: path.clone(),
                limits: self.limits,
                schema: schema.clone(),
            });
            Arc::new(StreamingTable::try_new(schema, vec![part])?)
        } else {
            // Materialised: parsed once and cached, so a query naming the
            // file twice reads it once. Prefer the streaming executor to
            // build it where the shape allows — it produces the same batches
            // (tests/streaming.rs is that equality) without ever holding the
            // file as a Vec<Vec<String>>.
            let batches = if streamable {
                stream::execute_batches(&spec, &path, self.limits)
            } else {
                engine::execute_batches(&spec, &path, self.limits)
            }
            .with_context(|| format!("executing parse spec for {}", path.display()))
            .map_err(|e| DataFusionError::External(format!("{e:#}").into()))?;
            let schema = batches[0].schema();
            Arc::new(MemTable::try_new(schema, partition(batches))?)
        };
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, table.clone());
        }
        Ok(table)
    }
}

/// One partition, holding the batches in file order.
///
/// Spreading them round-robin across partitions did let the scan run on more
/// cores, but a multi-partition MemTable emits partitions in whatever order
/// they finish: `SELECT *` over a file bigger than one batch then returned
/// its rows in a different order on every run, and `--frozen` stopped meaning
/// "same file, same answer". Repartitioning above the scan cost the same
/// thing and is off too: see [`session_confined`].
fn partition(batches: Vec<RecordBatch>) -> Vec<Vec<RecordBatch>> {
    vec![batches]
}

fn literal_str(e: Option<&Expr>) -> Option<String> {
    match e {
        Some(Expr::Literal(ScalarValue::Utf8(Some(s)))) => Some(s.clone()),
        Some(Expr::Literal(ScalarValue::LargeUtf8(Some(s)))) => Some(s.clone()),
        _ => None,
    }
}

/// Synchronous spec resolution used inside planning: fresh sidecar, or (if
/// allowed) an on-the-fly heuristic sniff. Never the LLM — that already
/// happened in the pre-pass.
fn resolve_spec_sync(path: &Path, frozen: bool, limits: Limits) -> Result<ParseSpec> {
    if !path.exists() {
        bail!("file not found: {}", path.display());
    }
    match sidecar::load(path)? {
        SidecarStatus::Fresh(sc) => Ok(sc.spec),
        SidecarStatus::Stale(_) if frozen => bail!(
            "--frozen: sidecar for {} exists but the file content changed \
             (hash mismatch). Re-run `tdy sniff` without --frozen.",
            path.display()
        ),
        SidecarStatus::Absent if frozen => bail!(
            "--frozen: no sidecar for {}. Run `tdy sniff {}` first.",
            path.display(),
            path.display()
        ),
        _ => {
            // The pre-pass normally handles this; reaching here means the
            // reference was not visible in the SQL text (a view, a prepared
            // statement). Heuristics only, and nothing is written.
            let s = sample::build(path, 16 * 1024, limits)?;
            let result = sniff::sniff(path, &s, limits)?;
            check_spec(&result.spec, path, limits)?;
            Ok(result.spec)
        }
    }
}

/// Every spec that reaches the executor has passed both gates: the
/// cross-field validation, and an actual run against the head of the real
/// file. A spec that cannot parse its own file is never written to a sidecar
/// and never used.
fn check_spec(spec: &ParseSpec, path: &Path, limits: Limits) -> Result<()> {
    if let Err(errs) = spec.validate() {
        bail!("the inferred spec is not valid:\n- {}", errs.join("\n- "));
    }
    engine::dry_run(spec, path, limits)
        .with_context(|| format!("the inferred spec fails on {}", path.display()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Pre-pass: find messy() references, make sure sidecars exist and are fresh
// ---------------------------------------------------------------------------

pub struct PreparedFile {
    pub path: PathBuf,
    pub method: InferenceMethod,
    pub confidence: Option<f32>,
    pub notes: Vec<String>,
}

/// What one sniffed file looks like to a machine caller.
pub fn sniff_json_value(path: &Path, prepared: &PreparedFile) -> Result<serde_json::Value> {
    let spec = sidecar::load(path)?
        .fresh_spec()
        .ok_or_else(|| anyhow!("internal: sidecar not fresh right after writing it"))?;
    Ok(serde_json::json!({
        "path": path.display().to_string(),
        "sidecar": sidecar::sidecar_path(path).display().to_string(),
        "method": match prepared.method {
            InferenceMethod::Heuristic => "heuristic",
            InferenceMethod::Llm => "llm",
            InferenceMethod::Manual => "manual",
        },
        "confidence": prepared.confidence,
        "notes": prepared.notes,
        "spec": spec,
    }))
}

pub async fn prepare_specs(sql: &str, cfg: &Config) -> Result<Vec<PreparedFile>> {
    let mut prepared = Vec::new();
    for r in sqlscan::find_messy_refs(sql) {
        let path = PathBuf::from(&r.path);
        prepared.push(ensure_sidecar(&path, cfg, r.hint.as_deref(), false).await?);
    }
    Ok(prepared)
}

/// Ensure a fresh sidecar exists for `path`, running heuristics and (when
/// needed and configured) the LLM. `force` re-infers even if fresh.
pub async fn ensure_sidecar(
    path: &Path,
    cfg: &Config,
    hint: Option<&str>,
    force: bool,
) -> Result<PreparedFile> {
    ensure_sidecar_opts(path, cfg, hint, force, sniff::SniffOpts::default()).await
}

pub async fn ensure_sidecar_opts(
    path: &Path,
    cfg: &Config,
    hint: Option<&str>,
    force: bool,
    opts: sniff::SniffOpts,
) -> Result<PreparedFile> {
    if !path.exists() {
        bail!("file not found: {}", path.display());
    }
    if !force {
        if let SidecarStatus::Fresh(sc) = sidecar::load(path)? {
            return Ok(PreparedFile {
                path: path.to_path_buf(),
                method: sc.provenance.method,
                confidence: sc.spec.confidence,
                notes: sc.spec.notes.clone(),
            });
        }
    }

    let s = sample::build(path, cfg.sample_bytes, cfg.limits)?;
    let draft = sniff::sniff_opts(path, &s, cfg.limits, opts)
        .with_context(|| format!("heuristic sniff of {}", path.display()))?;

    let (spec, method, model) = if draft.confidence >= cfg.confidence_threshold {
        (draft.spec, InferenceMethod::Heuristic, None)
    } else if cfg.backend != Backend::None {
        if cfg.is_remote() {
            eprintln!(
                "note: sending {} bytes sampled from {} to {} ({}) for spec inference",
                s.sampled_bytes,
                path.display(),
                cfg.backend.label(),
                cfg.model
            );
        }
        let inferred = infer::infer_spec(cfg, path, &s, Some(&draft), hint).await?;
        let mut spec = inferred.spec;
        // The same whole-file type check the heuristic tier gets. Without it
        // the model's spec was the *less* checked of the two, which is exactly
        // backwards: a model narrows a type from a sample it was shown, and
        // `testdata/late_surprise_*` is four files where the sample lies.
        if opts.verify {
            // No `probe_empty` evidence for a model-proposed spec — its
            // columns are not `draft`'s, so narrowing is skipped rather than
            // guessed at; widening (the part that matters for correctness)
            // still runs.
            sniff::verify_types(&mut spec, path, cfg.limits, &[]);
        }
        // A model may read two-digit years (`%y`), and the century they land
        // in is chrono's window unless the spec says otherwise — said here,
        // since the model's own notes need not mention it.
        let windows: Vec<String> =
            spec.columns.iter().filter_map(crate::spec::two_digit_year_note).collect();
        for n in windows {
            if !spec.notes.contains(&n) {
                spec.notes.push(n);
            }
        }
        (spec, InferenceMethod::Llm, Some(inferred.model))
    } else {
        eprintln!(
            "warning: heuristics are only {:.0}% confident about {} and no LLM \
             backend is configured; using the heuristic spec. Inspect it with \
             `tdy sniff {}` or configure a backend.",
            draft.confidence * 100.0,
            path.display(),
            path.display()
        );
        (draft.spec, InferenceMethod::Heuristic, None)
    };

    // Both tiers are gated the same way. The LLM path also dry-runs inside
    // its retry loop; doing it again here costs a few hundred rows and means
    // no unexecutable spec can ever reach a sidecar.
    check_spec(&spec, path, cfg.limits)?;

    let confidence = spec.confidence;
    let notes = spec.notes.clone();
    sidecar::save(
        path,
        &spec,
        ProvenanceInfo {
            method,
            model,
            prompt_version: matches!(method, InferenceMethod::Llm)
                .then(|| infer::PROMPT_VERSION.to_string()),
            sampled_bytes: Some(s.sampled_bytes),
        },
    )?;
    Ok(PreparedFile { path: path.to_path_buf(), method, confidence, notes })
}

// ---------------------------------------------------------------------------
// Query running + output
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Table,
    Csv,
    Json,
    Parquet,
}

impl OutputFormat {
    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "table" => Ok(Self::Table),
            "csv" => Ok(Self::Csv),
            "json" | "ndjson" | "jsonl" => Ok(Self::Json),
            "parquet" => Ok(Self::Parquet),
            other => bail!("unknown output format `{other}` (table | csv | json | parquet)"),
        }
    }

    pub fn from_path(p: &Path) -> Option<Self> {
        match p.extension()?.to_string_lossy().to_ascii_lowercase().as_str() {
            "csv" => Some(Self::Csv),
            "json" | "ndjson" | "jsonl" => Some(Self::Json),
            "parquet" | "pq" => Some(Self::Parquet),
            _ => None,
        }
    }

    /// What to write to a named output file whose extension we do not know.
    ///
    /// Guessing "table" here means `-o results.dat` prints to the terminal and
    /// writes nothing, exits 0, and looks like it worked.
    pub fn for_output_path(p: &Path) -> Result<Self> {
        Self::from_path(p).ok_or_else(|| {
            anyhow!(
                "cannot tell the output format from {:?}; use --format \
                 (table | csv | json | parquet) or a .csv/.json/.parquet extension",
                p.display().to_string()
            )
        })
    }
}

pub fn session(cfg: &Config, frozen: bool) -> SessionContext {
    session_rooted(cfg, frozen, None)
}

/// A session whose `messy()` and `dataset()` refuse, at open time, any path
/// that does not resolve under `root`. This is the MCP server's session: the
/// enforcement lives in the table functions themselves, so it holds whatever
/// path DataFusion's own parser hands them — not only for the references the
/// pre-pass happened to find.
pub fn session_rooted(cfg: &Config, frozen: bool, root: Option<PathBuf>) -> SessionContext {
    session_confined(cfg, frozen, root.map(Confinement::at_root))
}

/// [`session_rooted`], with a working directory of its own: a relative
/// `messy('x.csv')` joins onto `confine.base` instead of onto the root. See
/// [`Confinement`].
///
/// # One partition
///
/// The session runs every query in a single partition. DataFusion's default is
/// one per core, and above a single-partition scan that is a round-robin
/// repartition whose branches are merged as they finish: a `WHERE` returned
/// its rows in arrival order, a filtered `LIMIT` kept different rows, and a
/// `sum` over floats added its partial sums in arrival order, so its last
/// digits changed from run to run. Each is "same file, another answer".
/// Turning off the round-robin repartition alone still left a float sum over
/// a join varying, which is why this is the partition count and not that
/// switch. It costs little because the scan was already one partition and
/// parsing is most of a query: no difference on filters and aggregates over a
/// 108 MB file, +19% on a join producing 120M rows
/// (`docs/design/2026-12-17-measurements.md`).
///
/// Not covered: a `UNION ALL` of several scans is one partition per branch
/// whatever the session says, merged as they finish. `dataset()` is the union
/// that keeps its order.
pub fn session_confined(cfg: &Config, frozen: bool, confine: Option<Confinement>) -> SessionContext {
    let ctx = SessionContext::new_with_config(SessionConfig::new().with_target_partitions(1));
    let messy = match confine.clone() {
        Some(c) => MessyFunc::confined(frozen, cfg.limits, c),
        None => MessyFunc::new(frozen, cfg.limits),
    };
    ctx.register_udtf("messy", Arc::new(messy));
    ctx.register_udtf("dataset", Arc::new(DatasetFunc { limits: cfg.limits, root: confine }));
    ctx
}

/// `dataset('sales.tdy.sql')` — the members of a declared dataset, as one
/// relation.
///
/// Unlike `messy()`, this never plans and never writes, in frozen mode or out
/// of it. A query is a question; planning spends time, can spend money, and
/// mutates committed files. If the dataset is not ready, this says which file
/// and which command settles it.
#[derive(Debug)]
pub struct DatasetFunc {
    limits: Limits,
    /// See [`MessyFunc::root`]. For a dataset the root also confines what the
    /// target *reaches* — its lock's member paths — inside `dataset::resolve`.
    /// Only the target path named in the SQL joins onto `base`; a member is
    /// joined onto the target's own directory, which is a fact about the
    /// lock and not about where the reader happens to stand.
    root: Option<Confinement>,
}

impl TableFunctionImpl for DatasetFunc {
    fn call(&self, args: &[Expr]) -> DfResult<Arc<dyn TableProvider>> {
        let path = literal_str(args.first()).ok_or_else(|| {
            DataFusionError::Plan(
                "dataset() takes a path to a target file, e.g. dataset('sales.tdy.sql')".into(),
            )
        })?;
        let path = std::path::PathBuf::from(&path);
        let path = match &self.root {
            Some(c) => c
                .resolve(&path)
                .map_err(|e| DataFusionError::External(format!("{e:#}").into()))?,
            None => path,
        };
        crate::dataset::provider(&path, self.limits, self.root.as_ref().map(|c| c.root.as_path()))
            .map_err(|e| DataFusionError::External(format!("{e:#}").into()))
    }
}

pub async fn run_query(
    sql: &str,
    cfg: &Config,
    frozen: bool,
) -> Result<(Arc<Schema>, Vec<RecordBatch>)> {
    run_query_rooted(sql, cfg, frozen, None).await
}

/// [`run_query_confined`], with the caller's progress sink threaded through
/// so low-confidence pre-pass warnings become [`crate::progress::Event::Note`]
/// instead of `eprintln!` — the CLI has no sink and gets today's stderr
/// output unchanged; a TUI passes its own and stops being printed over.
pub async fn run_query_confined_with(
    sql: &str,
    cfg: &Config,
    frozen: bool,
    confine: Option<Confinement>,
    sink: Option<&crate::progress::Sink>,
) -> Result<(Arc<Schema>, Vec<RecordBatch>)> {
    if let Some(c) = &confine {
        for m in sqlscan::find_messy_refs(sql) {
            c.resolve(Path::new(&m.path))?;
        }
        for d in sqlscan::find_dataset_refs(sql) {
            c.resolve(Path::new(&d))?;
        }
    }
    if !frozen {
        report_to(&prepare_specs(sql, cfg).await?, cfg, sink);
    }
    let ctx = session_confined(cfg, frozen, confine);
    // Planning is where messy() runs, so our own errors surface here; unwrap
    // them so the user reads the sentence we wrote rather than DataFusion's
    // adapter chain repeating it.
    let df = ctx.sql(sql).await.map_err(unwrap_df)?;
    let schema: Arc<Schema> = Arc::new(df.schema().as_arrow().clone());
    let batches = df.collect().await.map_err(unwrap_df)?;
    Ok((schema, batches))
}

/// [`run_query`], confined: with `root` set, every file the query names must
/// resolve under it. Enforced twice on purpose — here, before the pre-pass,
/// so inference never samples (or writes a sidecar beside) a file outside
/// the root; and inside the table functions at open time, so the check also
/// holds for whatever DataFusion's own parser extracts. The pre-pass and the
/// planner tokenize the SQL independently; a check that only one of them
/// runs is a check the other can disagree with.
pub async fn run_query_rooted(
    sql: &str,
    cfg: &Config,
    frozen: bool,
    root: Option<PathBuf>,
) -> Result<(Arc<Schema>, Vec<RecordBatch>)> {
    run_query_confined(sql, cfg, frozen, root.map(Confinement::at_root)).await
}

/// [`run_query_rooted`], with a working directory of its own for relative
/// references — the console's, which `.cd` moves. The pre-pass below reaches
/// the file by ordinary relative I/O against the *process's* directory, so a
/// caller passing a `base` that is not the process's directory must align the
/// two for the duration of the call; `console::Session::run_sql` does exactly
/// that, and says why.
pub async fn run_query_confined(
    sql: &str,
    cfg: &Config,
    frozen: bool,
    confine: Option<Confinement>,
) -> Result<(Arc<Schema>, Vec<RecordBatch>)> {
    run_query_confined_with(sql, cfg, frozen, confine, None).await
}

/// DataFusion wraps our errors in `External(...)`, whose Display already
/// contains the message and whose `source()` contains it again — so the
/// default rendering prints every sentence twice. Unwrap to the innermost
/// message we actually wrote.
fn unwrap_df(e: DataFusionError) -> anyhow::Error {
    fn inner(e: DataFusionError) -> String {
        match e {
            DataFusionError::External(i) => i.to_string(),
            DataFusionError::Context(ctx, i) => {
                let msg = inner(*i);
                if msg.contains(&ctx) {
                    msg
                } else {
                    format!("{ctx}: {msg}")
                }
            }
            other => other.to_string(),
        }
    }
    anyhow!("{}", inner(e))
}

/// Warn about every low-confidence spec the pre-pass produced. With a sink,
/// each warning becomes one [`crate::progress::Event::Note`] — the header
/// line and its `- note` lines joined with `\n`, so a listener sees it as
/// one remark rather than a burst of unrelated-looking lines. With no sink
/// (the plain CLI), the lines go to stderr exactly as before.
fn report_to(prepared: &[PreparedFile], cfg: &Config, sink: Option<&crate::progress::Sink>) {
    for p in prepared {
        if let Some(c) = p.confidence {
            if c < cfg.confidence_threshold {
                let header = format!(
                    "note: spec for {} has confidence {:.2}; review with `tdy sniff {}`",
                    p.path.display(),
                    c,
                    p.path.display()
                );
                match sink {
                    Some(s) => {
                        let mut text = header;
                        for n in &p.notes {
                            text.push('\n');
                            text.push_str("      - ");
                            text.push_str(n);
                        }
                        s(crate::progress::Event::Note(text));
                    }
                    None => {
                        eprintln!("{header}");
                        for n in &p.notes {
                            eprintln!("      - {n}");
                        }
                    }
                }
            }
        }
    }
}

/// The table the CLI prints for a result, as a string — also what the
/// console's bare-SQL path shows on the screen (`Session::run_sql`) when no
/// `.output` route is active.
pub fn format_table(batches: &[RecordBatch]) -> Result<String> {
    let text =
        datafusion::arrow::util::pretty::pretty_format_batches(batches).context("formatting result")?;
    Ok(format!("{text}\n"))
}

pub fn write_output(
    schema: &Arc<Schema>,
    batches: &[RecordBatch],
    format: OutputFormat,
    output: Option<&Path>,
) -> Result<()> {
    match (format, output) {
        (OutputFormat::Table, out_path) => {
            let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
            if rows > 10_000 && out_path.is_none() {
                eprintln!(
                    "note: formatting {rows} rows as a table holds the whole result in \
                     memory twice; `-o results.parquet` (or .csv) streams instead"
                );
            }
            // `--format table -o file` used to print to the terminal, write
            // nothing, and exit 0.
            let mut w = writer_for(out_path)?;
            write!(w, "{}", format_table(batches)?).context("writing output")?;
            w.flush().context("writing output")?;
        }
        (OutputFormat::Csv, out) => {
            let mut w = writer_for(out)?;
            {
                let mut csv_w = datafusion::arrow::csv::WriterBuilder::new()
                    .with_header(true)
                    .build(&mut w);
                for b in batches {
                    csv_w.write(b).context("writing CSV")?;
                }
            }
            w.flush().context("flushing output")?;
        }
        (OutputFormat::Json, out) => {
            let mut w = writer_for(out)?;
            {
                let mut json_w = datafusion::arrow::json::LineDelimitedWriter::new(&mut w);
                json_w.write_batches(&batches.iter().collect::<Vec<_>>())?;
                json_w.finish()?;
            }
            w.flush().context("flushing output")?;
        }
        (OutputFormat::Parquet, Some(out)) => {
            let file = std::fs::File::create(out)
                .with_context(|| format!("creating {}", out.display()))?;
            let props = parquet_props();
            let mut pw = datafusion::parquet::arrow::ArrowWriter::try_new(
                BufWriter::new(file),
                schema.clone(),
                Some(props),
            )
            .context("opening parquet writer")?;
            for b in batches {
                pw.write(b).context("writing parquet")?;
            }
            pw.close().context("closing parquet file")?;
        }
        (OutputFormat::Parquet, None) => {
            bail!("parquet output needs --output <file> (refusing to write parquet to stdout)")
        }
    }
    Ok(())
}

fn parquet_props() -> datafusion::parquet::file::properties::WriterProperties {
    use datafusion::parquet::basic::{Compression, ZstdLevel};
    use datafusion::parquet::file::properties::WriterProperties;
    WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::try_new(3).unwrap_or_default()))
        .build()
}

fn writer_for(out: Option<&Path>) -> Result<Box<dyn Write>> {
    Ok(match out {
        Some(p) => Box::new(BufWriter::with_capacity(
            256 * 1024,
            std::fs::File::create(p).with_context(|| format!("creating {}", p.display()))?,
        )),
        None => Box::new(BufWriter::with_capacity(256 * 1024, std::io::stdout())),
    })
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// How `tdy sniff` was asked to run.
#[derive(Default)]
pub struct SniffCli<'a> {
    pub hint: Option<&'a str>,
    pub force: bool,
    pub no_llm: bool,
    pub quick: bool,
    pub json: bool,
}

/// `tdy sniff`, optionally as JSON: the sidecar's content plus what the run
/// concluded, one object, machine-readable — the shape the MCP tier returns.
pub async fn sniff_command(path: &Path, cfg: &Config, opts: SniffCli<'_>) -> Result<()> {
    if opts.json {
        let SniffCli { hint, force, no_llm, quick, .. } = opts;
        let cfg = if no_llm {
            let mut c = cfg.clone();
            c.backend = Backend::None;
            c
        } else {
            cfg.clone()
        };
        let prepared =
            ensure_sidecar_opts(path, &cfg, hint, force, sniff::SniffOpts { verify: !quick })
                .await?;
        println!("{}", serde_json::to_string_pretty(&sniff_json_value(path, &prepared)?)?);
        return Ok(());
    }
    print!("{}", crate::commands::sniff_text(path, cfg, opts).await?.text);
    Ok(())
}

/// Check a sidecar against its file without running a query: validate the
/// spec, confirm the fingerprint, and execute the spec over the head of the
/// file. Optionally re-stamp the fingerprint for a hand-edited sidecar.
pub fn validate_command(path: &Path, cfg: &Config, restamp: bool) -> Result<()> {
    print!("{}", crate::commands::validate_text(path, cfg, restamp)?);
    Ok(())
}

/// The proof behind `tdy validate`, with the outcome as a value: the spec is
/// valid, the fingerprint fresh (stamped first if asked — checked against the
/// file BEFORE being stamped), and the file still parses. Returns the spec's
/// notes. No printing, so the MCP tier can speak it.
pub fn validate_quiet(path: &Path, cfg: &Config, restamp: bool) -> Result<Vec<String>> {
    // `path` may be a member reference: `book.xlsx#Q1` is one sheet of a
    // workbook, whose sidecar is `book.xlsx#Q1.tdy.toml` beside it.
    let (mut file, mut sheet, mut region) = sidecar::resolve_ref(path)?;
    if !file.is_file() {
        if let Some(held) = crate::plans::resolve_held(&path.to_string_lossy()) {
            (file, sheet, region) = held;
        }
    }
    let (path, sheet) = (file.as_path(), sheet.as_deref());
    let sc_path = sidecar::sidecar_path_for(path, sheet, region);
    if !sc_path.exists() {
        // A member of a `plans = 'lock'` target has no sidecar: its plan is
        // the one the target's lock holds, and that is what is validated.
        if let Some((target, lock)) = crate::plans::find_holding_lock(path, sheet, region) {
            return validate_lock_held(path, sheet, region, &target, &lock, cfg, restamp);
        }
        bail!(
            "no sidecar at {}; run `tdy sniff {}` first",
            sc_path.display(),
            path.display()
        );
    }
    if restamp {
        // Check the spec against the file *before* recording that it matches:
        // stamping first would leave a fresh-looking sidecar whose spec is
        // known not to work, which is exactly the state --frozen trusts.
        let text = std::fs::read_to_string(&sc_path)
            .with_context(|| format!("cannot read sidecar {}", sc_path.display()))?;
        let candidate: crate::spec::Sidecar = toml::from_str(&text)
            .with_context(|| format!("sidecar {} is not a valid spec", sc_path.display()))?;
        if let Err(errs) = candidate.spec.validate() {
            bail!(
                "refusing to stamp an invalid spec in {}:\n- {}",
                sc_path.display(),
                errs.join("\n- ")
            );
        }
        engine::preview(&candidate.spec, path, cfg.limits, 200).with_context(|| {
            format!(
                "refusing to stamp: the spec in {} does not parse {}",
                sc_path.display(),
                path.display()
            )
        })?;
        sidecar::stamp_member(path, sheet, region, InferenceMethod::Manual)?;
    }
    match sidecar::load_member(path, sheet, region)? {
        SidecarStatus::Absent => bail!("no sidecar at {}", sc_path.display()),
        SidecarStatus::Stale(_) => bail!(
            "{} is stale: {} has changed since the spec was written.\n\
             Re-run `tdy sniff {}` to re-infer, or `tdy validate {} --stamp` to keep \
             the spec and accept the new contents.",
            sc_path.display(),
            path.display(),
            path.display(),
            path.display()
        ),
        SidecarStatus::Fresh(sc) => {
            engine::preview(&sc.spec, path, cfg.limits, 200)?;
            Ok(sc.spec.notes.clone())
        }
    }
}

/// `tdy validate` of a member whose plan a target's lock holds: the plan is
/// checked against the file exactly as a sidecar's is, and the first note
/// says where it lives. There is no sidecar to stamp.
fn validate_lock_held(
    path: &Path,
    sheet: Option<&str>,
    region: Option<u32>,
    target: &Path,
    lock: &crate::lockfile::Lock,
    cfg: &Config,
    restamp: bool,
) -> Result<Vec<String>> {
    let plans = crate::plans::Plans::new(target, Some(lock));
    let dir = crate::lockfile::target_dir(target);
    let rel = path.canonicalize()?.strip_prefix(dir.canonicalize()?)?.to_string_lossy().replace('\\', "/");
    let m = crate::member::MemberRef { path: rel, sheet: sheet.map(str::to_string), region };
    let Some(plan) = plans.plan_for(path, &m)? else {
        bail!("no sidecar at {}", sidecar::sidecar_path_for(path, sheet, region).display())
    };
    let held = format!("its plan is held in the lock of {} (spec {})", target.display(), crate::plans::short_id(plan.lock_id().unwrap_or_default()));
    if restamp {
        bail!(
            "{} has no sidecar to stamp: {held}. To give this member a plan of its own, write it a \
             sidecar with method = \"manual\"; `tdy fit {}` re-proves the lock's.",
            path.display(),
            target.display()
        );
    }
    if plan.edited() {
        bail!(
            "{}: {held}, and that plan was edited by hand: it no longer hashes to its id{}. \
             Re-run `tdy fit {}` to rebuild the lock.",
            path.display(),
            crate::plans::written_by_note(lock),
            target.display()
        );
    }
    if !plan.is_fresh(path)? {
        bail!(
            "{} has changed since its plan was recorded ({held}). Re-run `tdy fit {}`.",
            path.display(),
            target.display()
        );
    }
    engine::preview(&plan.spec, path, cfg.limits, 200)?;
    let mut notes = vec![format!("no sidecar — {held}")];
    notes.extend(plan.notes());
    Ok(notes)
}

/// Helper used by tests: query straight against a spec without sidecars.
pub fn spec_to_batch(spec: &ParseSpec, path: &Path) -> Result<RecordBatch> {
    engine::execute(spec, path, Limits::default()).map_err(|e| anyhow!("{e:#}"))
}
