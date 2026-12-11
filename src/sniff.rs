//! Tier-1 sniffer: deterministic heuristics that turn a file into a draft
//! ParseSpec plus a confidence score. High confidence -> the draft ships as
//! the spec (method = heuristic). Low confidence -> the draft goes to the
//! LLM tier as a starting point to correct (method = llm).
//!
//! The governing invariant is that **the sniffer can never propose a spec the
//! engine cannot execute, and never one that reads the wrong column.** The
//! way that is guaranteed is structural: the sniffer builds its column list
//! from the header of a table that has already had every structural transform
//! applied to it. There is no second, parallel notion of what the columns are
//! called — `ColumnSpec.source` is copied from the exact header the executor
//! will see.
//!
//! (It used to guess names from the *raw* header instead. Two columns both
//! called `Betrag` then produced two output columns both reading the first
//! one: the second column's numbers silently disappeared and the first one's
//! were duplicated.)

use std::path::Path;

use anyhow::{bail, Context, Result};
use chrono::{NaiveDate, NaiveDateTime};

use crate::config::Limits;
use crate::detect;
use crate::engine::{self, ExtractOpts, RawTable};
use crate::jsondoc::Node;
use crate::numfmt;
use crate::sample::{FileSample, FormatGuess, CONTINUES_MARKER};
use crate::spec::{
    ColumnSpec, DType, Extraction, NoMatchPolicy, ParseSpec, RaggedPolicy, Transform, ValueParsing,
};

/// How many rows the sniffer reads to make its decisions. Everything past
/// this is the executor's business, not the sniffer's.
pub(crate) const PROBE_ROWS: usize = 2000;
/// How many body rows inform a column's type guess.
pub(crate) const TYPE_SAMPLE: usize = 500;
/// A currency-formatted column is only ever typed `Decimal` at a scale equal
/// to the widest fractional part any *sampled* value actually has — never
/// wider, so nothing is ever rounded to reach it — but this is the backstop
/// against trusting that scale when it has clearly stopped meaning "money".
/// A double holds roughly 17 significant decimal digits, so a value in the
/// millions can carry on the order of ten fractional digits of genuine
/// IEEE-754 noise from an upstream spreadsheet formula and still be an
/// honest, exact fit at that scale; past this bound it is evidence of
/// something else, not a currency's usual 1-4 decimal places.
const MAX_MONEY_SCALE: usize = 15;

pub struct SniffResult {
    pub spec: ParseSpec,
    pub confidence: f32,
    /// Which columns (by index into `spec.columns`) were typed `Utf8` because
    /// every value the probe saw was null/NA — as opposed to `Utf8` because
    /// real text was seen. [`verify_types`] uses this to decide which columns
    /// it may narrow from whole-file evidence: a column with real text in the
    /// probe must never be narrowed, only one with no evidence at all.
    pub(crate) probe_empty: Vec<usize>,
}

/// Accumulates the reasons a spec might be wrong, so that the confidence
/// score and the human-readable notes can never drift apart.
#[derive(Default)]
struct Doubts {
    penalty: f32,
    notes: Vec<String>,
}

impl Doubts {
    fn add(&mut self, penalty: f32, note: impl Into<String>) {
        self.penalty += penalty;
        self.notes.push(note.into());
    }
    fn note(&mut self, note: impl Into<String>) {
        self.notes.push(note.into());
    }
    /// Skipping the top of a file is a guess that a header below it
    /// corroborates. With no header found anywhere, nothing corroborates it —
    /// and the rows thrown away may have *been* the header, malformed. That
    /// pair leaves tdy with no names for any column and one fewer row than
    /// the file has, which is worse than either half alone, so it costs more
    /// than either half alone. Found by the Pollock sweep, where a single
    /// stray quote in a header row put 32 files in exactly this state at a
    /// confidence just high enough not to ask anybody.
    fn add_unread_top(&mut self, skipped: u32) {
        if skipped == 0 {
            return;
        }
        self.add(
            0.15,
            format!(
                "{skipped} leading row(s) were discarded as non-tabular and no header was \
                 found below them, so the top of this file was not understood; if one of \
                 them was a malformed header, its column names are gone"
            ),
        );
    }

    fn finish(self, base: f32) -> (f32, Vec<String>) {
        ((base - self.penalty).clamp(0.0, 1.0), self.notes)
    }
}

/// How much work the sniffer should do before it answers.
#[derive(Debug, Clone, Copy)]
pub struct SniffOpts {
    /// Check every inferred type against the whole file. See [`verify_types`].
    ///
    /// On by default, because a type guessed from 500 rows is a guess about
    /// all the others and getting it wrong means a spec that dies mid-query.
    /// It costs a full read: about 6 s for a 141 MB CSV, 40 s for 987 MB,
    /// paid once when the sidecar is written rather than per query.
    pub verify: bool,
}

impl Default for SniffOpts {
    fn default() -> Self {
        SniffOpts { verify: true }
    }
}

/// A target's declared `encoding` as it applies to one text file — settled
/// by `fit::text_reading` from the file's bytes before anything is framed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeclaredEncoding {
    pub declared: &'static encoding_rs::Encoding,
    /// What the file is read as: the declared encoding, or UTF-8 for a file
    /// that is valid UTF-8 with non-ASCII bytes. `None` for a UTF-16 file,
    /// which the sample's own detection reads.
    pub read_as: Option<&'static encoding_rs::Encoding>,
    /// Non-ASCII bytes of a file kept as UTF-8, for the note.
    pub non_ascii: u64,
}

/// [`SniffOpts`] and what a target declares about the frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameOpts {
    pub sniff: SniffOpts,
    pub declared: Option<DeclaredEncoding>,
}

impl From<SniffOpts> for FrameOpts {
    fn from(sniff: SniffOpts) -> Self {
        FrameOpts { sniff, declared: None }
    }
}

/// What the note of a text member planned under a declared encoding begins
/// with, followed by the declared label and `;`. Every such member carries
/// it, which is how a retracted or changed declaration is seen in a plan
/// that still conforms ([`declared_label`]).
pub const ENCODING_DECLARED: &str = "encoding declared: ";
const AS_DECLARED: &str = "the text is read as the target declares";

/// The note of a member that is not a workbook, planned under a declared
/// `format`: this, then the declared label.
pub const FORMAT_DECLARED: &str = "format declared: ";

/// The declared encoding a plan's note says it was made under.
pub fn declared_label(note: &str) -> Option<&str> {
    note.strip_prefix(ENCODING_DECLARED)?.split(';').next()
}

/// A member read as something other than the declared encoding, because its
/// bytes state their own: shown in the pile report.
pub fn is_encoding_exception_note(note: &str) -> bool {
    note.starts_with(ENCODING_DECLARED) && !note.ends_with(AS_DECLARED)
}

/// Write a declared encoding into a text extraction, with its note. Nothing
/// for another extraction: the option says nothing about a workbook.
pub(crate) fn apply_declared(spec: &mut crate::spec::ParseSpec, d: DeclaredEncoding) {
    let enc = match &mut spec.extraction {
        Extraction::Delimited { encoding, .. }
        | Extraction::FixedWidth { encoding, .. }
        | Extraction::Lines { encoding, .. } => encoding,
        _ => return,
    };
    if let Some(e) = d.read_as {
        *enc = Some(e.name().to_ascii_lowercase());
    }
    let declared = d.declared.name().to_ascii_lowercase();
    let what = match d.read_as {
        Some(e) if e == d.declared => AS_DECLARED.to_string(),
        Some(_) => format!(
            "this file is valid UTF-8 ({} non-ASCII byte(s)) and is read as UTF-8, not as \
             {declared} — text that is valid UTF-8 states its encoding",
            d.non_ascii
        ),
        None => "this file is UTF-16 by its byte order mark or zero bytes and is read as that".to_string(),
    };
    spec.notes.retain(|n| !n.starts_with(ENCODING_DECLARED));
    spec.notes.push(format!("{ENCODING_DECLARED}{declared}; {what}"));
}

pub fn sniff(path: &Path, sample: &FileSample, limits: Limits) -> Result<SniffResult> {
    sniff_opts(path, sample, limits, SniffOpts::default())
}

/// What the note about an encoding nothing in the file states begins with,
/// so the pile report can show it.
/// The note for a trailing summary row (`Total`) the frame cuts.
pub const SUMMARY_ROW_DROPPED: &str = "dropped a trailing summary row";

/// Is this the frame's note that rows above the header are not read
/// ("skipped 5 leading row(s) before the header", "skipped 3 leading
/// non-tabular row(s)")? `fit` carries it and the pile report shows it: a
/// title block is usually only that, but a label row cut with it ("Current
/// Dollars" above the first of several stacked tables) is information the
/// reading no longer has.
pub fn is_skipped_leading_note(n: &str) -> bool {
    n.starts_with("skipped ") && n.contains(" leading ")
}

pub const ENCODING_GUESSED: &str = "encoding guessed: ";

/// Is `label` a legacy multi-byte encoding — one under which a byte that is
/// ASCII can be the second half of another character? A wrong guess of one
/// of these changes text that was plain ASCII in the file (`\x8c_r` read as
/// Shift_JIS is one kanji and an `r`: the underscore is gone), which a wrong
/// single-byte guess never does.
pub fn is_multibyte_guess(label: &str) -> bool {
    use encoding_rs::*;
    Encoding::for_label(label.as_bytes()).is_some_and(|e| {
        [SHIFT_JIS, EUC_JP, ISO_2022_JP, GBK, GB18030, BIG5, EUC_KR].contains(&e)
    })
}

/// Decide a text extraction's encoding when the plan is made, and say so.
///
/// A file that is valid UTF-8 (or UTF-16 by its byte order mark) states its
/// encoding; anything else is a statistical guess. Before this, a guess was
/// never mentioned, and when the sample happened to be ASCII it was not even
/// recorded: `encoding` stayed unset and every execution guessed again from
/// the whole file. A mostly-ASCII file with a few corrupt bytes was read as
/// Shift_JIS that way, with nothing said.
///
/// With `whole` (the verification pass is on) the guess is made from the
/// whole file — the bytes an execution would judge — and written into the
/// spec. Either way a guessed legacy encoding gets a note, and a multi-byte
/// one caps the confidence: `fit` makes it a review reason.
fn settle_encoding(
    spec: &mut crate::spec::ParseSpec,
    path: &Path,
    limits: Limits,
    whole: bool,
    declared: Option<DeclaredEncoding>,
) {
    // Declared, nothing is guessed: `fit::text_reading` has read the bytes.
    if let Some(d) = declared {
        apply_declared(spec, d);
        return;
    }
    let enc = match &mut spec.extraction {
        Extraction::Delimited { encoding, region: None, .. } => encoding,
        Extraction::FixedWidth { encoding, .. } | Extraction::Lines { encoding, .. } => encoding,
        _ => return,
    };
    let mut evidence = None;
    if whole {
        match crate::stream::valid_utf8(path, limits) {
            Ok(true) => {
                // The sample's edges can fake a tear; the whole file cannot.
                if enc.is_some() {
                    *enc = Some("utf-8".to_string());
                }
                return;
            }
            Ok(false) => {
                let Ok(bytes) =
                    crate::fileio::read_all(path, limits.max_file_bytes, limits.max_decompressed_bytes)
                else {
                    return;
                };
                let found = crate::sample::detect_encoding(&bytes);
                *enc = Some(found.name().to_ascii_lowercase());
                evidence = Some(bytes.iter().filter(|b| !b.is_ascii()).count());
            }
            Err(_) => return,
        }
    }
    let Some(label) = enc.clone() else { return };
    let Some(found) = encoding_rs::Encoding::for_label(label.as_bytes()) else { return };
    if [encoding_rs::UTF_8, encoding_rs::UTF_16LE, encoding_rs::UTF_16BE].contains(&found) {
        return;
    }
    let from = match evidence {
        Some(n) => format!("its {n} non-ASCII byte(s)"),
        None => "the non-ASCII bytes of a sample".to_string(),
    };
    let multibyte = is_multibyte_guess(&label);
    let risk = if multibyte {
        ", a multi-byte encoding under which bytes that are ASCII can be read as part of \
         another character"
    } else {
        ""
    };
    spec.notes.push(format!(
        "{ENCODING_GUESSED}this file is not valid UTF-8 and nothing in it names its encoding; \
         it is read as {label}{risk}, chosen from {from} — if text reads wrong, set `encoding` \
         in the sidecar"
    ));
    if multibyte {
        spec.confidence = Some(spec.confidence.unwrap_or(1.0).min(0.5));
    }
}

pub fn sniff_opts(
    path: &Path,
    sample: &FileSample,
    limits: Limits,
    opts: SniffOpts,
) -> Result<SniffResult> {
    sniff_framed(path, sample, limits, opts.into())
}

pub(crate) fn sniff_framed(
    path: &Path,
    sample: &FileSample,
    limits: Limits,
    FrameOpts { sniff: opts, declared }: FrameOpts,
) -> Result<SniffResult> {
    let mut res = match sample.format {
        FormatGuess::Excel => sniff_excel(path, sample, limits),
        FormatGuess::Json => sniff_json(path, limits),
        FormatGuess::Delimited | FormatGuess::Unknown => sniff_text(path, sample, limits),
    }?;
    settle_encoding(&mut res.spec, path, limits, opts.verify, declared);
    if opts.verify {
        verify_types(&mut res.spec, path, limits, &res.probe_empty);
    } else {
        // Said in the sidecar rather than only on the terminal, because the
        // sidecar is what a colleague reads six months later and the claim
        // "these are the types" is weaker here than it looks.
        res.spec.notes.push(
            "types were inferred from a sample and NOT checked against the whole file \
             (--quick): a value further in may not fit, and the query will say so when it \
             reaches one — except a literal no double holds (more than 17 significant digits, \
             or an integer past 2^53 no double equals) in a float64 column, which parses and is \
             read rounded without a word. Re-run `tdy sniff` without --quick to check."
                .to_string(),
        );
    }
    Ok(res)
}

/// Check every inferred type against the **whole file**, and widen the ones
/// that do not hold.
///
/// A type inferred from the first 500 rows is a guess about all the others,
/// and real exports break it as a matter of course. Three files from a corpus
/// of twenty-six public data-wrangling repositories, none of them contrived:
///
/// * `hotels.csv` — `children` is an integer for 40,600 rows and then `NA`;
/// * `202306-divvy-tripdata.csv` — `start_station_id` is digits until row 708
///   and `TA1309000067` after it;
/// * `animalRescue.csv` — `incidentnumber` gains a `-18112015` suffix at row
///   4067.
///
/// Every one of those produced a spec that validated, sniffed confidently, and
/// then died mid-query naming a row. Erroring was correct — the alternative is
/// a wrong number — but it was avoidable, and "correct refusal" is not the
/// same as working.
///
/// So the guess is checked and, where it fails, widened to text. Text always
/// holds, so this terminates; and widening loses no information, because the
/// value was already going to be unreadable as the guessed type. The note says
/// which column and why, so a user who wants the narrow type knows exactly
/// what to fix.
///
/// The one direction this does not go is text staying text forever for lack
/// of evidence: a column whose probe was entirely null/NA is typed `Utf8` by
/// default (there was nothing to guess from), and a text guess never
/// *fails*, so the widen loop above never revisits it — `p7` in
/// `individual_results_df.csv` types as text while `p1`-`p6` are whole
/// numbers, because its only non-null values sit at rows 21,513-21,655, past
/// the probe. `probe_empty` (indices into `spec.columns`, from the sniffer
/// that built this spec) names exactly those columns, and this pass narrows
/// one **only** when it is in that list — never a column that had real text
/// in the probe, which is what keeps widening's guarantee intact — **and**
/// the whole file's values unanimously support a narrower type (see
/// [`crate::stream::verify`]'s `narrow` parameter). A narrowing is recorded
/// in a note exactly like a widening is, so it is visible rather than silent.
///
/// This costs a full read of the file. That is affordable only because
/// extraction streams — before that it would have cost eight times the file in
/// memory — and it is paid once, when the sidecar is written, not per query.
/// Narrowing rides the same read: no second pass over the file.
pub fn verify_types(
    spec: &mut crate::spec::ParseSpec,
    path: &Path,
    limits: Limits,
    probe_empty: &[usize],
) {
    let narrow: Vec<usize> = probe_empty
        .iter()
        .copied()
        .filter(|&i| spec.columns.get(i).is_some_and(|c| c.dtype == DType::Utf8))
        .collect();
    // Nothing to check if every column is already text and none of them is a
    // narrowing candidate — that is the only case with nothing to learn from
    // a read of the file.
    if narrow.is_empty() && spec.columns.iter().all(|c| c.dtype == DType::Utf8) {
        return;
    }
    let mut v = match crate::stream::verify(spec, path, limits, &narrow) {
        Ok(v) => v,
        // A file that cannot be read at all is not this function's problem —
        // the caller's own execution reports it properly. But silence here
        // reads as "verified, and clean", which is a stronger claim than
        // "could not check", so say which one happened.
        Err(e) => {
            spec.notes.push(format!(
                "types were NOT checked against the whole file ({e:#}); they rest on the                  sample alone"
            ));
            spec.confidence = Some(spec.confidence.unwrap_or(1.0).min(0.6));
            return;
        }
    };

    // Drop repeated headers first, then re-check the types: a header sitting
    // in the middle of the data is text in every column, so leaving it in
    // would widen every numeric column in the file and hide the real cause.
    if v.repeated_header_rows > 0 {
        // Only when the names came from the file. With no header row the
        // sniffer invents `col_1`, `col_2`, … and a data row that happens to
        // spell those out is not provably a header — it is a row somebody
        // would lose.
        // A header exists only if something promoted one; otherwise the
        // sniffer invented `col_1`, `col_2`, … and those names are ours, not
        // the file's.
        let named_by_the_file = spec
            .transforms
            .iter()
            .any(|t| matches!(t, Transform::PromoteHeader { .. }));
        if spec.columns.len() > 1 && named_by_the_file {
            // Match the WHOLE row, not its first cell. A pattern anchored on
            // one column deletes every row whose first field happens to equal
            // that header — an `invoice` column containing the literal value
            // "invoice", say — which is real data destroyed on the strength of
            // a detection that proved something else entirely. The executor
            // joins a row with tabs when `column` is None, so this matches
            // exactly the rows that were counted.
            let joined = spec
                .columns
                .iter()
                .map(|c| regex::escape(c.source_name()))
                .collect::<Vec<_>>()
                .join("\t");
            spec.transforms.push(Transform::DropRowsMatching {
                pattern: format!("^{joined}$"),
                column: None,
            });
            spec.notes.push(format!(
                "{DROPPED_NOTE}{} row(s) identical to the header — the file looks like several \
                 exports concatenated together",
                v.repeated_header_rows
            ));
            if let Ok(again) = crate::stream::verify(spec, path, limits, &narrow) {
                v = again;
            }
        }
    }

    // Narrowing happens before the `failing.is_empty()` exit below, because a
    // narrowed column was `Utf8` and text never fails — the exit that
    // (correctly) skips the widen loop when there is nothing to widen would
    // otherwise also skip the one case this function exists to add.
    for (i, dtype, parse) in &v.narrowed {
        let Some(col) = spec.columns.get_mut(*i) else { continue };
        spec.notes.push(format!(
            "column `{}`: the probe (the sniffer's first ~{TYPE_SAMPLE} rows) saw no values \
             for this column, so it was kept as text; the whole file's values are all present \
             and uniformly {}, so it has been narrowed to that.",
            col.name,
            type_word(dtype)
        ));
        col.dtype = dtype.clone();
        col.parse = parse.clone();
    }
    // Same evidence, an unsafe conclusion: every value was a number but not
    // every value was whole. `guess_type` would send a consistently-scaled
    // fractional column to `Decimal`, never `Float64` — money must not go
    // through binary floating point — and a bounded tracker cannot tell
    // `Decimal` from an ordinary float without the whole sample in hand. So
    // the column stays `Utf8` (already is; nothing to mutate), and this says
    // why rather than leaving the sniffer silent about having looked.
    for i in &v.narrow_fractional {
        let Some(col) = spec.columns.get(*i) else { continue };
        spec.notes.push(format!(
            "column `{}`: the probe (the sniffer's first ~{TYPE_SAMPLE} rows) saw no values \
             for this column; later values are fractional, and choosing between decimal and \
             float needs the full type inference, so it was left as text. Set the dtype in \
             the sidecar if you know it.",
            col.name
        ));
    }

    // A float64 column whose literals parse but do not all come back from a
    // double: widened, exactly as a parse failure widens it, to the exact
    // home every value in the file has — DECIMAL at the widest scale any
    // value has, or text. A column that also fails to parse is the failure
    // below's to report.
    for f in &v.inexact_floats {
        if v.failing.iter().any(|(i, _)| *i == f.column) {
            continue;
        }
        let Some(col) = spec.columns.get_mut(f.column) else { continue };
        let why = format!(
            "{:?} (row {}) would read back from a float64 as {}",
            f.value, f.row, f.reads_as
        );
        match f.decimal_scale {
            Some(scale) => {
                col.dtype = DType::Decimal { precision: 38, scale };
                spec.notes.push(format!(
                    "column `{}`: read as decimal({scale}) — {why}; the scale is the widest \
                     any value in the file has",
                    col.name
                ));
            }
            None => {
                col.dtype = DType::Utf8;
                col.parse = ValueParsing::default();
                spec.notes.push(format!(
                    "column `{}`: kept as text — {why}, and not every value fits decimal(38, s)",
                    col.name
                ));
            }
        }
    }

    if v.failing.is_empty() {
        return;
    }
    let total = v.rows;
    for (i, why) in v.failing {
        let Some(off) = v.offenders.iter().find(|o| o.column == i) else {
            continue;
        };
        let shown: Vec<String> = off
            .examples
            .iter()
            .map(|(row, val)| format!("{val:?} (row {row})"))
            .collect();
        // "at least", once counting stopped — a capped number printed bare
        // reads as exact.
        let count = if off.capped {
            format!("at least {}", off.count)
        } else {
            off.count.to_string()
        };
        let Some(col) = spec.columns.get_mut(i) else { continue };
        let was = col.dtype.clone();
        col.dtype = DType::Utf8;
        col.parse = ValueParsing::default();
        // Say what the cast said: a value outside a double's range is a
        // number, just not one a float64 can hold.
        let what = if was == DType::Float64 && why.contains("outside a double's range") {
            "outside a double's range".to_string()
        } else {
            format!("not {}", type_word(&was))
        };
        spec.notes.push(format!(
            "column `{}`: kept as text — {} of {} values are {}: {}. \
             If those are strays rather than data, drop them with a \
             `drop_rows_matching` transform and narrow the type by hand.",
            col.name,
            count,
            total,
            what,
            shown.join(", ")
        ));
    }
    // The sniffer was wrong about something, and saying so is the point of
    // having a confidence at all.
    spec.confidence = spec.confidence.map(|c| (c - 0.1).max(0.0));
}

fn type_word(d: &DType) -> &'static str {
    match d {
        DType::Utf8 => "text",
        DType::Bool => "a boolean",
        DType::Int64 => "an integer",
        DType::Float64 => "a number",
        DType::Decimal { .. } => "a decimal",
        DType::Date { .. } => "a date",
        DType::Timestamp { .. } => "a timestamp",
    }
}


// ---------------------------------------------------------------------------
// Text: log lines, then delimited, then fixed width
// ---------------------------------------------------------------------------

fn sniff_text(path: &Path, sample: &FileSample, limits: Limits) -> Result<SniffResult> {
    let head = sample_head(sample);
    if head.trim().is_empty() {
        bail!("{} is empty", path.display());
    }

    // A recognised log format is a much stronger signal than any delimiter
    // score, and the delimited sniffer would otherwise carve log lines up on
    // whatever punctuation happens to be most regular.
    if let Some(p) = detect::detect_log_pattern(head) {
        if let Ok(r) = sniff_lines(path, sample, &p, limits) {
            return Ok(r);
        }
    }

    let delim = pick_delimiter(head);
    // Try column alignment when no delimiter carries the file: either none
    // was found at all (one field per line) or the best one is unconvincing.
    if delim.modal_fields < 2 || delim.score < 0.6 {
        if let Some(fields) = detect::detect_fixed_width(head) {
            if let Ok(r) = sniff_fixed_width(path, sample, fields, limits) {
                return Ok(r);
            }
        }
    }
    sniff_delimited(path, sample, delim, limits)
}

fn sample_head(sample: &FileSample) -> &str {
    sample.body.split(CONTINUES_MARKER).next().unwrap_or(&sample.body)
}

fn sample_tail(sample: &FileSample) -> Option<&str> {
    let mut parts = sample.body.split(CONTINUES_MARKER);
    parts.next();
    parts.next()
}

/// The last non-empty line the sample shows, whether the file was read whole
/// or only at its ends. Footer detection needs the real end of the file, not
/// the end of a probe window.
fn last_line(sample: &FileSample) -> Option<&str> {
    let region = sample_tail(sample).unwrap_or_else(|| sample_head(sample));
    region.lines().rev().find(|l| !l.trim().is_empty())
}

struct DelimGuess {
    delimiter: char,
    score: f32,
    modal_fields: usize,
}

fn pick_delimiter(head: &str) -> DelimGuess {
    let mut best: Option<DelimGuess> = None;
    for cand in [',', ';', '\t', '|'] {
        let counts = csv_field_counts(head, cand);
        if counts.is_empty() {
            continue;
        }
        let modal = modal(&counts).unwrap_or(1);
        if modal < 2 {
            continue;
        }
        let lead = counts.iter().take_while(|c| **c != modal).count();
        let body = &counts[lead..];
        let consistent =
            body.iter().filter(|c| **c == modal).count() as f32 / body.len().max(1) as f32;
        let score = consistent * (1.0 + (modal.min(20) as f32) / 40.0) - 0.02 * lead as f32;
        if best.as_ref().map(|b| score > b.score).unwrap_or(true) {
            best = Some(DelimGuess { delimiter: cand, score, modal_fields: modal });
        }
    }
    // No candidate produced more than one field. That is a legitimate shape
    // (a single-column list) but it is also what an unrecognised layout looks
    // like, so it is reported as one field rather than as a confident guess.
    best.unwrap_or(DelimGuess { delimiter: ',', score: 1.0, modal_fields: 1 })
}

fn sniff_delimited(
    path: &Path,
    sample: &FileSample,
    delim: DelimGuess,
    limits: Limits,
) -> Result<SniffResult> {
    let mut doubts = Doubts::default();
    if delim.score < 0.85 && delim.modal_fields > 1 {
        doubts.add(0.2, "delimiter inference was ambiguous");
    }
    if delim.modal_fields < 2 {
        // Every line became one value. For a single-column list that is
        // right; for a report or a log it means the layout was not
        // recognised, and saying so is the difference between a tool that
        // failed and a tool that pretended to succeed.
        doubts.add(
            0.35,
            "no delimiter or column alignment was found: each line is being read as a \
             single value. If this is a fixed-width report or a log format, pass a \
             hint to the LLM tier or write the extraction by hand in the sidecar.",
        );
    }

    let extraction = Extraction::Delimited {
        delimiter: delim.delimiter,
        quote: Some('"'),
        escape: None,
        // An encoding guessed from ASCII-only bytes says nothing, and freezing
        // it into the spec would apply that non-guess to the parts of the file
        // we never looked at. Leaving it unset lets the executor decide from
        // the whole file.
        encoding: if sample.ascii_only { None } else { sample.encoding.clone() },
        comment: None,
        ragged: RaggedPolicy::PadNulls,
        region: None,
    };

    let mut table = engine::extract(&extraction, path, &ExtractOpts::capped(limits, PROBE_ROWS))
        .with_context(|| format!("probing {}", path.display()))?;
    if table.rows.is_empty() {
        bail!("no rows detected in {}", path.display());
    }

    // Leading rows whose arity differs from the modal one are title junk.
    let counts: Vec<usize> = table.rows.iter().map(|r| r.len()).collect();
    let modal_arity = modal(&counts).unwrap_or(1);
    // Leading rows of the wrong width are title junk — but in a file where
    // *every* row has a different width, "leading" is all of them, and
    // skipping them would leave nothing to promote a header from.
    //
    // A title line padded to the table's width (`Report 2025;;`, as Excel's
    // "Save as CSV" writes one) has the modal arity, so arity alone reads it
    // as the header. A leading run of rows whose only filled field is the
    // first is a title run — but only when the row after it is then promoted
    // as the header and has two or more filled fields. A single column with a
    // trailing `;`, a headerless file whose first record has empty fields,
    // and an `id;;;` header are all "first cell only" too, and the first cut
    // of this rule cut their rows; failing the condition, the arity-only
    // count stands exactly as before, and a run reaching the end of the
    // probe is never a title.
    let arity_leading = counts.iter().take_while(|c| **c != modal_arity).count();
    let padded_leading = table
        .rows
        .iter()
        .take_while(|r| r.len() != modal_arity || is_padded_title(r))
        .count();
    let leading = match table.rows.get(padded_leading) {
        Some(next)
            if padded_leading > arity_leading
                && next.iter().filter(|c| !c.trim().is_empty()).count() >= 2
                && matches!(header_verdict(&table.rows[padded_leading..]), HeaderVerdict::Present) =>
        {
            padded_leading
        }
        _ => arity_leading,
    };
    let skip_head = leading.min(counts.len().saturating_sub(2)) as u32;
    if skip_head > 0 {
        doubts.add(0.05, format!("skipped {skip_head} leading non-tabular row(s)"));
    }
    if counts.iter().skip(skip_head as usize).any(|c| *c != modal_arity) {
        doubts.add(0.15, "rows have differing field counts; short rows are padded with nulls");
    }

    // Corroborate against the *sample*'s head and tail, not the head-only
    // probe table: for a file longer than `PROBE_ROWS`, `table.rows` never
    // reaches the tail, so a label that only recurs there would read as 0
    // occurrences and be wrongly treated as rare.
    let footer_evidence = footer_sample_rows(sample, delim.delimiter);
    let skip_tail = footer_rows(last_line(sample), Some(delim.delimiter), &footer_evidence);
    if skip_tail > 0 {
        doubts.note(SUMMARY_ROW_DROPPED);
    }
    // A summary row that is not the last row is invisible to the check above.
    // Ask the same question of the sample's tail, where such a row still sits
    // in its original position relative to the trailing notes that hide it.
    note_interior_summary(&footer_evidence, modal_arity, &mut doubts);

    let mut transforms = Vec::new();
    if skip_head > 0 || skip_tail > 0 {
        transforms.push(Transform::SkipRows { head: skip_head, tail: skip_tail });
    }
    engine::apply_transforms(&mut table, &transforms)?;

    match header_verdict(&table.rows) {
        HeaderVerdict::Present => {
            let t = Transform::PromoteHeader { rows: 1, join: " ".into() };
            engine::apply_transforms(&mut table, std::slice::from_ref(&t))?;
            transforms.push(t);
        }
        HeaderVerdict::Absent => {
            // A single all-text column is the one shape header_verdict cannot
            // settle structurally: the first row is a cell like any other,
            // so "the header" and "a record" look identical (2026-09-03
            // corpus audit: SOLUTION_FILES.txt, requirements.txt,
            // workflows-version.txt). Name that ambiguity specifically
            // rather than the generic no-header doubt, since the fix here
            // is the same either way — promote_header in the sidecar — but
            // the reason to reach for it is not "no header was found", it
            // is "tdy could not tell".
            if table.width() == 1
                && table.rows.iter().all(|r| r.first().is_none_or(|v| !looks_scalar(v)))
            {
                doubts.add(
                    0.2,
                    "one all-text column: the first row cannot be told apart from the rest, \
                     so it was read as data. If it is a header, add promote_header to the \
                     sidecar.",
                );
            } else {
                doubts.add(0.1, "no header row detected; columns are named col_1, col_2, ...");
                doubts.add_unread_top(skip_head);
            }
        }
        HeaderVerdict::AbsentButSuspicious => {
            doubts.add(
                0.3,
                "the first row is a full row of distinct labels but every column it heads \
                 holds the same kind of value it does, so it was read as data. If it is \
                 really a header, add promote_header to the sidecar.",
            );
        }
    }

    note_trailing_blocks(&table, &mut doubts);

    finish(extraction, transforms, table, 0.95, doubts, &std::collections::HashSet::new())
}

/// A row of several fields whose only non-empty one is the first.
fn is_padded_title(row: &[String]) -> bool {
    row.len() > 1
        && row.first().is_some_and(|c| !c.trim().is_empty())
        && row[1..].iter().all(|c| c.trim().is_empty())
}

fn sniff_lines(
    path: &Path,
    sample: &FileSample,
    p: &detect::LinePattern,
    limits: Limits,
) -> Result<SniffResult> {
    let mut doubts = Doubts::default();
    doubts.note(format!(
        "recognised as a {} log: {} of {} sampled lines are records",
        p.name,
        p.records,
        p.records + p.skipped
    ));
    if p.skipped > 0 {
        // Dropping lines is the right behaviour for banners and stack traces,
        // but it is still dropping data, so it is said out loud.
        doubts.add(
            0.05,
            format!(
                "{} sampled line(s) do not match the pattern and are skipped \
                 (continuation lines, banners); set on_no_match = \"error\" to fail instead",
                p.skipped
            ),
        );
    }
    let extraction = Extraction::Lines {
        pattern: p.pattern.clone(),
        encoding: if sample.ascii_only { None } else { sample.encoding.clone() },
        on_no_match: NoMatchPolicy::Skip,
    };
    let table = engine::extract(&extraction, path, &ExtractOpts::capped(limits, PROBE_ROWS))
        .with_context(|| format!("probing {}", path.display()))?;
    if table.rows.is_empty() {
        bail!("the log pattern matched no lines");
    }
    finish(extraction, vec![], table, 0.9, doubts, &std::collections::HashSet::new())
}

fn sniff_fixed_width(
    path: &Path,
    sample: &FileSample,
    fields: Vec<crate::spec::FixedField>,
    limits: Limits,
) -> Result<SniffResult> {
    let mut doubts = Doubts::default();
    doubts.add(
        0.15,
        format!(
            "read as a fixed-width report with {} columns; check the field boundaries",
            fields.len()
        ),
    );
    let named = fields.iter().any(|f| !f.name.starts_with("col_"));
    let extraction = Extraction::FixedWidth {
        encoding: if sample.ascii_only { None } else { sample.encoding.clone() },
        fields,
    };
    let mut table = engine::extract(&extraction, path, &ExtractOpts::capped(limits, PROBE_ROWS))
        .with_context(|| format!("probing {}", path.display()))?;
    if table.rows.is_empty() {
        bail!("no rows detected");
    }
    // The names came from the first line, which is therefore a header row and
    // must not also be data.
    let mut transforms = Vec::new();
    if named {
        let t = Transform::SkipRows { head: 1, tail: 0 };
        engine::apply_transforms(&mut table, std::slice::from_ref(&t))?;
        transforms.push(t);
    }
    finish(extraction, transforms, table, 0.8, doubts, &std::collections::HashSet::new())
}

// ---------------------------------------------------------------------------
// Excel
// ---------------------------------------------------------------------------

fn sniff_excel(path: &Path, sample: &FileSample, limits: Limits) -> Result<SniffResult> {
    let mut doubts = Doubts::default();
    let sheet = pick_sheet(path, sample, limits);
    if sample.sheets.len() > 1 {
        doubts.note(format!(
            "workbook has {} sheets; reading {:?}",
            sample.sheets.len(),
            sheet.as_deref().unwrap_or("the first")
        ));
    }
    sniff_excel_sheet(path, sheet, limits, doubts)
}

/// Frame one sheet of a workbook: title rows, footer, header promotion.
///
/// Split out of [`sniff_excel`] so `fit` can frame *every* sheet when the
/// workbook has several — each sheet gets its own framing, because "the data
/// starts on row 4 under a merged band" is a fact about a sheet, not about
/// the file.
fn sniff_excel_sheet(
    path: &Path,
    sheet: Option<String>,
    limits: Limits,
    doubts: Doubts,
) -> Result<SniffResult> {
    let extraction = Extraction::Excel {
        sheet_name: sheet,
        sheet_index: None,
        range: None,
        region_ordinal: None,
    };
    sniff_excel_extraction(path, extraction, limits, doubts)
}

/// The sheet sniffer over a given Excel extraction — a whole sheet, or one
/// block of it (`range` + `region_ordinal`, see [`frame_excel_block`]).
fn sniff_excel_extraction(
    path: &Path,
    extraction: Extraction,
    limits: Limits,
    doubts: Doubts,
) -> Result<SniffResult> {
    // No row cap here, unlike the text formats: calamine materialises the
    // whole sheet to answer any question about it, so capping saves nothing
    // and would hide the last row — which is exactly where a "Total" line
    // lives. `limits.max_cells` is the real guard.
    let table = engine::extract(&extraction, path, &ExtractOpts::full(limits))
        .with_context(|| format!("probing {}", path.display()))?;
    let money = match &extraction {
        Extraction::Excel { sheet_name: Some(s), .. } => crate::xlmoney::money_columns(path, s),
        _ => Default::default(),
    };
    sniff_excel_table(extraction, table, &money, doubts)
}

/// One sheet of a workbook, opened once per discovery and gating pass: its
/// used range and the money columns its number formats declare
/// (sheet-absolute indices). Framing a sheet's blocks from this instead of
/// from the path keeps each pass to one workbook open per sheet, however
/// many blocks it has.
pub(crate) struct OpenSheet {
    pub name: String,
    pub range: calamine::Range<calamine::Data>,
    money: std::collections::HashSet<usize>,
}

impl OpenSheet {
    pub(crate) fn open(path: &Path, sheet: &str, limits: Limits) -> Result<OpenSheet> {
        let mut wb = engine::open_workbook(path, &limits)?;
        let range = engine::checked_worksheet_range(&mut wb, sheet, &limits)?;
        Ok(OpenSheet {
            name: sheet.to_string(),
            range,
            money: crate::xlmoney::money_columns(path, sheet),
        })
    }

    /// Frame the whole sheet, as [`frame_excel_sheet`] does from the path.
    pub(crate) fn frame_whole(&self, limits: Limits) -> Result<crate::spec::ParseSpec> {
        self.frame(None, None, limits)
    }

    /// Frame one block of it — `a1`, carrying the block's `ordinal` — as
    /// [`frame_excel_block`] does from the path.
    pub(crate) fn frame_block(&self, a1: String, ordinal: u32, limits: Limits) -> Result<crate::spec::ParseSpec> {
        self.frame(Some(a1), Some(ordinal), limits)
    }

    fn frame(&self, a1: Option<String>, ordinal: Option<u32>, limits: Limits) -> Result<crate::spec::ParseSpec> {
        let table = engine::excel_table_from(
            &self.range,
            &self.name,
            a1.as_deref(),
            ordinal.is_some(),
            &ExtractOpts::full(limits),
        )?;
        let extraction = Extraction::Excel {
            sheet_name: Some(self.name.clone()),
            sheet_index: None,
            range: a1,
            region_ordinal: ordinal,
        };
        sniff_excel_table(extraction, table, &self.money, Doubts::default()).map(|r| r.spec)
    }
}

/// The sheet sniffer over a table already extracted, with the sheet's money
/// columns as sheet-absolute indices.
fn sniff_excel_table(
    extraction: Extraction,
    mut table: RawTable,
    money_abs: &std::collections::HashSet<usize>,
    mut doubts: Doubts,
) -> Result<SniffResult> {
    if table.rows.is_empty() {
        bail!("sheet appears to be empty");
    }

    // Read directly from the zip, before calamine's own richer-but-narrower
    // view of the workbook takes over: it never carries a cell's number
    // format past `open_workbook_auto`, and that format is the only honest
    // signal that a column is money (see `xlmoney`). `xlmoney` decodes
    // sheet-*absolute* column indices from cell references (`<c r="D10">`
    // is column 3, whatever else is on the sheet) — but `table`'s column 0
    // is wherever calamine's used range actually starts, which is sheet
    // column A only when the data does too. A sheet with a title or a blank
    // margin in column A pushes every real column over, and binding on the
    // unshifted index would either miss the money column entirely or, worse,
    // silently land on a different one. `table.col_offset`, read from this
    // same extraction (never recomputed independently — see its own doc),
    // is what reconciles the two. `skip_rows`/`promote_header` below only
    // ever remove *rows*, never reorder or drop a column, so once shifted by
    // the offset a column index still matches the header's index by the
    // time `finish` builds column specs from it.
    let money_columns: std::collections::HashSet<usize> = {
        let offset = table.col_offset as usize;
        money_abs.iter().filter_map(|c| c.checked_sub(offset)).collect()
    };
    let width = table.width();
    let non_empty = |r: &Vec<String>| r.iter().filter(|c| !c.trim().is_empty()).count();

    // The header is the first substantially populated row that is followed by
    // another populated row.
    let mut header_idx = 0usize;
    for (i, r) in table.rows.iter().enumerate() {
        let ok = non_empty(r) as f32 >= 0.6 * width as f32;
        let next_ok = table
            .rows
            .get(i + 1)
            .map(|n| non_empty(n) as f32 >= 0.5 * width as f32)
            .unwrap_or(false);
        if ok && next_ok {
            header_idx = i;
            break;
        }
    }
    // Never skip past a row that is itself a header.
    //
    // The bars above are fractions of the *grid* width, and `next_ok` asks
    // the row *after* the candidate to clear one too. On a wide ragged sheet
    // — institutions reporting different numbers of sports, rows running
    // from a handful of cells to the full grid — a row-1 header that fills
    // every column is rejected because the first data row under it is
    // sparse, and the scan then walks into the data until two consecutive
    // rows happen to be dense enough. On the EADA `Schools.xlsx` family it
    // stopped 217 rows in and silently discarded seven universities,
    // reporting only "skipped 217 leading row(s) before the header".
    //
    // So when the first row is substantially populated AND reads as a header
    // over the rows below it, it *is* the header, whatever the pair-scan
    // found deeper down. This deliberately does not touch a genuine title
    // block: those rows are sparse prose, fail the populated bar, and do not
    // read as a header, so the skip that removes them stands.
    if header_idx > 0
        && non_empty(&table.rows[0]) as f32 >= 0.6 * width as f32
        && matches!(header_verdict(&table.rows), HeaderVerdict::Present)
    {
        header_idx = 0;
    }
    if header_idx > 0 {
        doubts.add(0.1, format!("skipped {header_idx} leading row(s) before the header"));
    }

    // Footer detection reads the *last row of the sheet*. Reading the last row
    // of a truncated probe window instead is how "Total" rows used to survive
    // into the data of any sheet longer than the window — and a total row in
    // the data doubles every sum computed from it.
    let last_row_cells: Option<Vec<String>> = table.rows.last().cloned();
    let skip_tail = if table.truncated {
        doubts.add(
            0.05,
            format!(
                "sheet is longer than the {PROBE_ROWS}-row probe; a trailing total row \
                 would not have been noticed"
            ),
        );
        0
    } else {
        // Test the cells, not a joined line: a summary row often carries its
        // label in the second column ("2025" | "Total" | 5051.25).
        last_row_cells.as_deref().map(|cells| footer_row_cells(cells, &table.rows)).unwrap_or(0)
    };
    if skip_tail > 0 {
        doubts.note(SUMMARY_ROW_DROPPED);
    }

    let header_row_has_gaps = table
        .rows
        .get(header_idx)
        .map(|r| r.iter().any(|c| c.trim().is_empty()))
        .unwrap_or(false);

    let mut transforms = Vec::new();
    if header_idx > 0 || skip_tail > 0 {
        let t = Transform::SkipRows { head: header_idx as u32, tail: skip_tail };
        engine::apply_transforms(&mut table, std::slice::from_ref(&t))?;
        transforms.push(t);
    }

    // Only promote a header if the first row actually reads like one; a sheet
    // that starts straight into data would otherwise lose its first record.
    match header_verdict(&table.rows) {
        HeaderVerdict::Present => {
            let t = Transform::PromoteHeader { rows: 1, join: " ".into() };
            engine::apply_transforms(&mut table, std::slice::from_ref(&t))?;
            transforms.push(t);
            if header_row_has_gaps {
                doubts.add(
                    0.2,
                    "the header row has blank cells: this may be a multi-row or merged \
                     header, which needs promote_header with rows > 1",
                );
            }
        }
        HeaderVerdict::Absent => {
            doubts.add(0.15, "no header row detected; columns are named col_1, col_2, ...");
            doubts.add_unread_top(header_idx as u32);
        }
        HeaderVerdict::AbsentButSuspicious => {
            doubts.add(
                0.3,
                "the first row is a full row of distinct labels but every column it heads \
                 holds the same kind of value it does, so it was read as data. If it is \
                 really a header, add promote_header to the sidecar.",
            );
        }
    }

    note_trailing_blocks(&table, &mut doubts);
    note_interior_summary(&table.rows, table.width(), &mut doubts);

    finish(extraction, transforms, table, 0.9, doubts, &money_columns)
}

/// Frame one named sheet, for `fit`'s sheet elimination. The doubts a
/// sniff would record are irrelevant there — the declared table either
/// binds or it does not — so they start empty.
pub(crate) fn frame_excel_sheet(
    path: &Path,
    sheet: &str,
    limits: Limits,
) -> Result<crate::spec::ParseSpec> {
    sniff_excel_sheet(path, Some(sheet.to_string()), limits, Doubts::default())
        .map(|r| r.spec)
}

/// Sniff one stacked block of a text file as if it were its own file: copy
/// the block's own raw lines out to a scratch file with the same extension
/// (so format guessing — which reads the extension, not the bytes — sees a
/// `.csv` for a `.csv`), then run the ordinary sniffer over that. This is
/// the whole reason a block gets the sniffer's full machinery — title rows,
/// separator/date inference, type widening — rather than a cut-down pass of
/// its own that could disagree with what a plain file gets. `draft` drafts
/// a block from it, and `fit` frames a region with it, so a block's
/// separator and header are the block's own, never the whole file's (whose
/// banner can out-vote the table on the separator).
///
/// The scratch file lives in `fileio`'s own process-lifetime cache
/// (`$TMPDIR/tdy-<pid>/scratch/`), removed here and, whatever happens, by
/// `fileio::clear_cache()` at exit — so the one production path that needs
/// a temporary file costs the published crate no dependency.
pub(crate) fn sniff_text_block(
    path: &Path,
    window: crate::spec::RowWindow,
    limits: Limits,
    opts: FrameOpts,
) -> Result<crate::spec::ParseSpec> {
    let bytes = block_bytes(path, window, limits)
        .with_context(|| format!("reading block {} of {}", window.ordinal, path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("csv");
    let tmp = crate::fileio::scratch_file(&format!("block.{ext}"))
        .context("creating a scratch file for the block")?;
    std::fs::write(&tmp, &bytes).with_context(|| {
        format!("writing block {} of {} to a scratch file", window.ordinal, path.display())
    })?;
    let sniffed = (|| {
        let read_as = opts.declared.and_then(|d| d.read_as);
        let sample = crate::sample::build_as(&tmp, 16 * 1024, limits, read_as)
            .with_context(|| format!("sampling block {} of {}", window.ordinal, path.display()))?;
        sniff_framed(&tmp, &sample, limits, opts)
            .map(|r| r.spec)
            .with_context(|| format!("sniffing block {} of {}", window.ordinal, path.display()))
    })();
    let _ = std::fs::remove_file(&tmp);
    sniffed
}

/// The raw bytes of one stacked block, by physical line number — the same
/// indexing `regions_of` counted `window` against, so a window it returned
/// names exactly these lines and no others.
fn block_bytes(path: &Path, window: crate::spec::RowWindow, limits: Limits) -> Result<Vec<u8>> {
    let real = crate::fileio::materialize(path, limits.max_decompressed_bytes)?;
    let file = std::fs::File::open(real.as_ref())
        .with_context(|| format!("cannot open {}", path.display()))?;
    let mut reader = std::io::BufReader::new(file);
    let mut out = Vec::new();
    let mut index: u64 = 0;
    let mut buf: Vec<u8> = Vec::new();
    loop {
        if index >= window.end {
            break;
        }
        buf.clear();
        let n = std::io::BufRead::read_until(&mut reader, b'\n', &mut buf)
            .with_context(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        if index >= window.start {
            out.extend_from_slice(&buf);
        }
        index += 1;
    }
    Ok(out)
}

/// Prefer the first sheet that actually holds a table over a cover sheet.
///
/// One workbook open for all sheets: calamine re-parses the whole archive on
/// every open, so asking sheet by sheet costs a full parse per sheet.
pub(crate) fn pick_sheet(path: &Path, sample: &FileSample, limits: Limits) -> Option<String> {
    let shapes = engine::excel_sheet_shapes(path, limits).ok()?;
    // A cover page is prose and a legend is a two-column glossary; the data
    // sheet is the one with quantities in it. Rank by "has numbers at all"
    // first and by size second, and break ties toward the earlier sheet —
    // workbooks put their data before their appendices.
    let best = shapes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.rows >= 3 && s.cols >= 2)
        .max_by_key(|(i, s)| (s.numeric_cells > 0, s.rows, usize::MAX - i));
    best.map(|(_, s)| s.name.clone())
        .or_else(|| shapes.first().map(|s| s.name.clone()))
        .or_else(|| sample.sheets.first().cloned())
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

fn sniff_json(path: &Path, limits: Limits) -> Result<SniffResult> {
    let mut doubts = Doubts::default();
    let text = crate::engine::read_json_document(path, limits)?;
    let trimmed = text.trim_start();

    let (lines, pointer, record) = match Node::parse(&text) {
        Ok(doc) => match &doc {
            Node::Array(_) => (false, None, false),
            Node::Object(_) => {
                // The records array may be nested — `{"data": {"items": [...]}}`
                // is as common in API dumps as a top-level one.
                let mut found = Vec::new();
                find_record_arrays(&doc, &mut String::new(), &mut found, 0);
                if found.is_empty() {
                    // An empty array is the ordinary "no results" export:
                    // zero records, and the envelope around them is not one.
                    if let Some(empty) = first_empty_array(&doc, &mut String::new(), 0) {
                        bail!("{}", empty_array_message(&empty));
                    }
                    // Nothing to be a table of: the document is the record,
                    // and a directory of them is the table.
                    doubts.note(RECORD_NOTE);
                    // ...unless every top-level value is itself an object:
                    // `{"ace": {...}, "bob": {...}}` is as likely a map of
                    // records keyed by name. Read (no value is wrong), never
                    // confidently.
                    let map = doc.sorted_entries();
                    if map.len() >= 2 && map.iter().all(|(_, v)| v.is_object()) {
                        let keys: Vec<String> = map.iter().take(2).map(|(k, _)| format!("`{k}`")).collect();
                        doubts.add(
                            0.25,
                            format!(
                                "every top-level value is an object — this may be a map of records \
                                 keyed by {}, … rather than one record",
                                keys.join(", ")
                            ),
                        );
                    }
                    (false, None, true)
                } else {
                    // Prefer arrays of objects, then longer, then shallower.
                    found.sort_by_key(|c| (!c.of_objects, usize::MAX - c.len, c.depth, c.pointer.clone()));
                    let best = &found[0];
                    // The array keeps its reading — `messy('report.json')` on
                    // a document whose point is its `rows` must not start
                    // returning one row — but the other reading is named.
                    // An empty array beside the one read is zero records,
                    // and a person choosing between readings should see it.
                    let mut empties = Vec::new();
                    empty_arrays(&doc, &mut String::new(), 0, &mut empties);
                    for e in &empties {
                        doubts.note(format!("`{e}` is empty — zero records"));
                    }
                    if found.len() > 1 {
                        doubts.add(
                            0.25,
                            format!(
                                "the document has {} candidate record arrays; reading {:?}. \
                                 Set `pointer` in the sidecar to choose a different one, {RECORD_ALTERNATIVE}.",
                                found.len(),
                                best.pointer
                            ),
                        );
                    } else if best.depth > 1 {
                        doubts.note(format!(
                            "records read from the nested array at {:?}; {RECORD_ALTERNATIVE}",
                            best.pointer
                        ));
                    } else {
                        doubts.note(format!("records read from the array at {:?}; {RECORD_ALTERNATIVE}", best.pointer));
                    }
                    (false, Some(best.pointer.clone()), false)
                }
            }
            _ => bail!("JSON document is a scalar; nothing tabular to extract"),
        },
        Err(_) if trimmed.starts_with('{') || trimmed.starts_with('[') => {
            // Not one valid document: NDJSON.
            (true, None, false)
        }
        Err(e) => bail!("file has a .json-ish extension but does not parse as JSON: {e}"),
    };
    // The probe below reads the document again; this copy is done with, and
    // keeping it would hold two beside the probe's tree.
    drop(text);

    let extraction = Extraction::Json { lines, pointer, record };
    let table = engine::extract(&extraction, path, &ExtractOpts::capped(limits, PROBE_ROWS))
        .with_context(|| format!("probing {}", path.display()))?;
    finish(extraction, vec![], table, 0.95, doubts, &std::collections::HashSet::new())
}

/// The refusal for a root object whose only arrays are empty.
fn empty_array_message(pointer: &str) -> String {
    format!(
        "`{pointer}` is an empty array — zero records. If the document itself is the \
         record, set `record = true` in the sidecar ([spec.extraction])"
    )
}

/// The first empty array in a document, by the same walk (and the same
/// depth bound) [`find_record_arrays`] makes for non-empty ones.
fn first_empty_array(v: &Node, prefix: &mut String, depth: usize) -> Option<String> {
    if depth > 6 {
        return None;
    }
    match v {
        Node::Array(a) if a.is_empty() => Some(prefix.clone()),
        Node::Object(_) => v.sorted_entries().into_iter().find_map(|(k, child)| {
            let mark = prefix.len();
            prefix.push('/');
            prefix.push_str(&escape_pointer_token(k));
            let found = first_empty_array(child, prefix, depth + 1);
            prefix.truncate(mark);
            found
        }),
        _ => None,
    }
}

/// Every empty array in a document, by the same bounded walk.
pub(crate) fn empty_arrays(v: &Node, prefix: &mut String, depth: usize, out: &mut Vec<String>) {
    if depth > 6 || out.len() > 64 {
        return;
    }
    match v {
        Node::Array(a) if a.is_empty() => out.push(prefix.clone()),
        Node::Object(_) => {
            for (k, child) in v.sorted_entries() {
                let mark = prefix.len();
                prefix.push('/');
                prefix.push_str(&escape_pointer_token(k));
                empty_arrays(child, prefix, depth + 1, out);
                prefix.truncate(mark);
            }
        }
        _ => {}
    }
}

/// [`empty_arrays`] of a file's document; empty for anything unreadable.
pub(crate) fn empty_arrays_in(path: &Path, limits: Limits) -> Vec<String> {
    let Ok(text) = crate::engine::read_json_document(path, limits) else { return Vec::new() };
    let Ok(doc) = Node::parse(&text) else { return Vec::new() };
    let mut out = Vec::new();
    empty_arrays(&doc, &mut String::new(), 0, &mut out);
    out
}

/// For `fit`: the record frame of a root object the sniffer declines because
/// its only arrays are empty, with the first of them. A pile's target may
/// still bind the envelope's own keys; that is the target's decision, not a
/// reading the sniffer makes on its own.
pub(crate) fn empty_array_record_frame(path: &Path, limits: Limits) -> Option<(ParseSpec, String)> {
    let text = crate::engine::read_json_document(path, limits).ok()?;
    let doc = Node::parse(&text).ok()?;
    if !doc.is_object() {
        return None;
    }
    let mut found = Vec::new();
    find_record_arrays(&doc, &mut String::new(), &mut found, 0);
    if !found.is_empty() {
        return None;
    }
    let empty = first_empty_array(&doc, &mut String::new(), 0)?;
    let spec = ParseSpec {
        extraction: Extraction::Json { lines: false, pointer: None, record: true },
        transforms: Vec::new(),
        columns: Vec::new(),
        confidence: None,
        notes: Vec::new(),
    };
    Some((spec, empty))
}

/// The words every note uses for a literal no double is (`numfmt::Shape::
/// float_unsafe`): `"v" would read back from a float64 as …`. The draft
/// finds such a column by them.
pub(crate) const NO_DOUBLE: &str = "would read back from a float64 as";

/// The value a note names as one no double is, for column `column`, if the
/// sniff typed that column away from float64 for that reason.
pub(crate) fn no_double_value(spec: &ParseSpec, column: &str) -> Option<String> {
    let prefix = format!("column `{column}`: ");
    let note = spec.notes.iter().find(|n| n.starts_with(&prefix) && n.contains(NO_DOUBLE))?;
    let start = note.find('"')? + 1;
    let len = note[start..].find('"')?;
    Some(note[start..start + len].to_string())
}

/// What the sniffer says about a root object with no array in it.
pub(crate) const RECORD_NOTE: &str = "this document is one object and is read as one record";

/// The other reading of a root object that holds arrays, named beside the one
/// the sniffer picked.
const RECORD_ALTERNATIVE: &str = "or the document itself as one record (`record = true`)";

/// RFC 6901: `~` is `~0` and `/` is `~1`.
pub(crate) fn escape_pointer_token(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

pub(crate) struct ArrayCandidate {
    pub(crate) pointer: String,
    len: usize,
    of_objects: bool,
    depth: usize,
}

/// Every record-array pointer in the document, best-ranked first.
///
/// This is `fit`'s half of the JSON ambiguity story: the sniffer, with no
/// target, can only rank the candidates and say it is unsure. A *declared*
/// table changes the problem — each candidate can be tried against it, and
/// "exactly one produces the declared columns" is a proof by elimination
/// where "the longest array of objects" was a guess.
pub(crate) fn json_record_pointers(path: &Path, limits: Limits) -> Vec<String> {
    let Ok(text) = crate::engine::read_json_document(path, limits) else {
        return Vec::new();
    };
    let Ok(doc) = Node::parse(&text) else {
        return Vec::new();
    };
    if !doc.is_object() {
        return Vec::new();
    }
    let mut found = Vec::new();
    find_record_arrays(&doc, &mut String::new(), &mut found, 0);
    found.sort_by_key(|c| (!c.of_objects, usize::MAX - c.len, c.depth, c.pointer.clone()));
    found.into_iter().map(|c| c.pointer).collect()
}

/// Walk the document for arrays that could be the records array.
fn find_record_arrays(
    v: &Node,
    prefix: &mut String,
    out: &mut Vec<ArrayCandidate>,
    depth: usize,
) {
    // Deeply nested configuration files are not record sources; stop before
    // the search becomes a crawl of the whole document.
    if depth > 6 || out.len() > 64 {
        return;
    }
    match v {
        Node::Array(a) if !a.is_empty() => {
            out.push(ArrayCandidate {
                pointer: prefix.clone(),
                len: a.len(),
                of_objects: a.iter().take(8).all(|e| e.is_object()),
                depth,
            });
        }
        Node::Object(_) => {
            for (k, child) in v.sorted_entries() {
                let mark = prefix.len();
                prefix.push('/');
                prefix.push_str(&escape_pointer_token(k));
                find_record_arrays(child, prefix, out, depth + 1);
                prefix.truncate(mark);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Shared machinery
// ---------------------------------------------------------------------------

/// Turn a fully transformed probe table into a spec.
///
/// This is the single place column specs are created, and it takes its names
/// from `table.header` — the exact header the executor will see, after every
/// transform in `transforms` has run. That is what makes the sniffer's output
/// executable by construction.
fn finish(
    extraction: Extraction,
    transforms: Vec<Transform>,
    mut table: RawTable,
    base_confidence: f32,
    mut doubts: Doubts,
    money_columns: &std::collections::HashSet<usize>,
) -> Result<SniffResult> {
    // Did the file give us its column names? `ensure_header` is about to
    // invent `col_1, col_2, …` if it did not, and the all-text doubt below
    // turns on the difference.
    // A file laid out for reading rather than analysis: its header is made of
    // period labels and its first column of variable names. Reported, never
    // acted on — the same signature belongs to an ordinary wide report that
    // wants `unpivot`, and only a person knows which one they are looking at.
    note_reading_layout(&table, &mut doubts);

    let named_by_file = table.header.is_some();
    table.ensure_header()?;
    let header = table.header.clone().unwrap_or_default();
    if header.is_empty() {
        bail!("no columns detected");
    }
    let body: Vec<&Vec<String>> = table.rows.iter().take(TYPE_SAMPLE).collect();
    let (columns, probe_empty) = guess_columns(&header, &body, &mut doubts, money_columns);

    // A table that types as almost entirely text can mean the layout was
    // misread — but only when the file did not also tell us its column
    // names. The 2026-09-04 flagged-file adjudication found this doubt
    // unearned on file after file that is simply textual by nature: cocktail
    // recipes measured in "1 1/2 oz", animal-complaint categories, TV-episode
    // notes, villager names. Each carried a real header and typed correctly,
    // and this 0.15 was the only thing pushing them from 0.95 to 0.7999 —
    // just under the flag line — which is how people learn to ignore
    // warnings. The ratio alone cannot tell those from a genuine misreading:
    // both groups are 100% text. Having to invent the names is what makes
    // "everything is text" suspicious rather than merely true.
    if columns.len() >= 3 && !named_by_file {
        let utf8 = columns.iter().filter(|c| c.dtype == DType::Utf8).count() as f32;
        if utf8 / columns.len() as f32 > 0.8 && !body.is_empty() {
            doubts.add(0.15, "nearly every column typed as text; the layout may be misread");
        }
    }

    // No format in `DATE_FORMATS`/`TS_FORMATS` reads `%y` today, so this says
    // nothing yet; it is here so that one added there names its century
    // window rather than arriving silently.
    for c in &columns {
        if let Some(n) = crate::spec::two_digit_year_note(c) {
            doubts.note(n);
        }
    }

    let (confidence, notes) = doubts.finish(base_confidence);
    let spec = ParseSpec {
        extraction,
        transforms,
        columns,
        confidence: Some(confidence),
        notes,
    };
    Ok(SniffResult { spec, confidence, probe_empty })
}

fn csv_field_counts(text: &str, delimiter: char) -> Vec<usize> {
    if !delimiter.is_ascii() {
        return Vec::new();
    }
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter as u8)
        .from_reader(text.as_bytes());
    rdr.records().filter_map(|r| r.ok()).map(|r| r.len()).collect()
}

fn modal(counts: &[usize]) -> Option<usize> {
    let mut m: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for c in counts {
        *m.entry(*c).or_insert(0) += 1;
    }
    m.into_iter().max_by_key(|(w, n)| (*n, *w)).map(|(c, _)| c)
}

/// Words that name a summary line in the languages this tool grew up around.
///
/// A *field* must be exactly one of these (optionally with a trailing colon):
/// "Total" is a summary label, but "Total Quality AG" is a customer, and
/// dropping that company's last invoice because its name starts with "Total"
/// is silent data loss.
const FOOTER_FIELD: &str = r"(?i)^\s*(total|totals|summe|gesamt|gesamtsumme|zwischensumme|subtotal|sub-total|sum|endsumme|insgesamt|grand total)\s*:?\s*$";
/// For files with no delimiter, the whole line is tested as a prefix instead.
const FOOTER_LINE: &str = r"(?i)^\s*(total|totals|summe|gesamt|gesamtsumme|zwischensumme|subtotal|sum|endsumme|insgesamt)\b";

/// Case-folded, quote- and whitespace-trimmed comparison key for a cell.
fn footer_key(cell: &str) -> String {
    cell.trim().trim_matches('"').to_lowercase()
}

/// How many sampled rows carry `needle` in column `idx`? Used to tell a
/// summary label from a routine category value in the same position.
fn column_occurrences(sampled: &[Vec<String>], idx: usize, needle: &str) -> usize {
    sampled
        .iter()
        .filter(|row| row.get(idx).map(|c| footer_key(c) == needle).unwrap_or(false))
        .count()
}

/// Parse delimited text into rows of fields, quote-aware. Used only to
/// corroborate a candidate footer label against text already sampled — never
/// to build data, so a malformed record is simply skipped (`filter_map`)
/// rather than reported.
fn parse_sample_rows(text: &str, delimiter: char) -> Vec<Vec<String>> {
    if !delimiter.is_ascii() {
        return Vec::new();
    }
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter as u8)
        .from_reader(text.as_bytes());
    rdr.records().filter_map(|r| r.ok()).map(|r| r.iter().map(str::to_string).collect()).collect()
}

/// Every row the *sample* shows for a delimited file, head and tail alike —
/// the same evidence `last_line` draws its candidate row from.
///
/// Corroborating against a head-only probe (`table.rows`, capped at
/// `PROBE_ROWS`) missed a label that only recurs after the probe window: a
/// 2,600-row file with 100 trailing rows sharing a label read as 0
/// occurrences from the head alone, and the genuinely-repeated last row was
/// dropped anyway — the identical bug this rarity check exists to close,
/// just moved to a bigger file. The sample's tail is already in hand (no new
/// I/O) and is exactly where a real trailing cluster would show up.
fn footer_sample_rows(sample: &FileSample, delimiter: char) -> Vec<Vec<String>> {
    let mut rows = parse_sample_rows(sample_head(sample), delimiter);
    if let Some(tail) = sample_tail(sample) {
        rows.extend(parse_sample_rows(tail, delimiter));
    }
    rows
}

/// Does this row (as separate cells) look like a summary row?
///
/// The label alone is not evidence: a value like "total" can be a routine
/// category (`subsector = "total"`, 2,288 times in one audited file), and
/// dropping the last row on the strength of it silently deleted a real
/// record. `sampled` is this sheet's other rows, over the same column: the
/// label must appear (almost) nowhere else in it — the same rarity check
/// `footer_rows` applies to delimited files. Unlike `footer_rows`, this path
/// corroborates against the *whole* sheet (Excel probing reads it whole
/// regardless), not a bounded sample — the two functions see different
/// amounts of evidence, and that asymmetry is fine, not incidental.
fn footer_row_cells(cells: &[String], sampled: &[Vec<String>]) -> u32 {
    let re = regex::Regex::new(FOOTER_FIELD).expect("static regex");
    let matched = cells.iter().enumerate().find(|(_, c)| re.is_match(c.trim().trim_matches('"')));
    u32::from(
        matched
            .map(|(idx, value)| column_occurrences(sampled, idx, &footer_key(value)) <= 1)
            .unwrap_or(false),
    )
}

/// The last row that could be data, ignoring what cannot be: trailing blank
/// rows and legend/footnote prose.
///
/// A summary row is only ever tested as the file's *last* row, so anything
/// below a `Total` hides it. This is what "below" has to mean, and it takes
/// two answers because neither alone covers the real files. The backward walk
/// over blank and prose-lead rows catches `PCA_Report_FY18Q3.xls`, whose
/// trailing block is a blank and one disclaimer — two rows short of what
/// [`trailing_prose_block`] needs to fire. That block detector, when it does
/// fire, reaches further than the walk can: its extent is "blank or
/// under-width", so it crosses the short line buried in a legend
/// (`ttb_brewery_size_2016.xlsx`, `PCA_Report_FY17Q3.xls`) that stops a walk
/// requiring every row to look like prose. Whichever reaches further up wins.
fn last_data_row(rows: &[Vec<String>], width: usize) -> Option<usize> {
    let lead_re = regex::Regex::new(PROSE_LEAD).expect("static regex");
    let non_data = |row: &Vec<String>| {
        let first = row.iter().map(|c| c.trim()).find(|c| !c.is_empty());
        match first {
            None => true, // a blank row
            Some(c) => (c.len() > 40 && c.contains(' ')) || lead_re.is_match(c),
        }
    };
    let mut end = rows.len();
    while end > 0 && non_data(&rows[end - 1]) {
        end -= 1;
    }
    if let Some((n, _)) = trailing_prose_block(rows, width) {
        end = end.min(rows.len() - n);
    }
    (end > 0).then(|| end - 1)
}

/// A corroborated summary row that is NOT the last row, because blank or
/// footnote rows sit below it. Returns its label and how many trailing
/// non-data rows hid it.
///
/// Returns `None` when the summary row *is* the last row: that case is
/// already handled by dropping it (`skip_rows { tail }`), and an interior row
/// cannot be expressed that way. Consistent with the rule the other
/// multi-row shapes follow, this only ever produces a doubt — the sniffer
/// notices and says so, and a human decides with `drop_rows_matching`.
fn interior_summary_row(rows: &[Vec<String>], width: usize) -> Option<(String, usize)> {
    let idx = last_data_row(rows, width)?;
    let below = rows.len() - idx - 1;
    if below == 0 || footer_row_cells(&rows[idx], rows) == 0 {
        return None;
    }
    let re = regex::Regex::new(FOOTER_FIELD).expect("static regex");
    let label = rows[idx]
        .iter()
        .find(|c| re.is_match(c.trim().trim_matches('"')))
        .map(|c| c.trim().trim_matches('"').to_string())?;
    Some((label, below))
}

/// The doubt both sniffers raise for [`interior_summary_row`].
fn note_interior_summary(rows: &[Vec<String>], width: usize, doubts: &mut Doubts) {
    if let Some((label, below)) = interior_summary_row(rows, width) {
        doubts.add(
            0.3,
            format!(
                "a summary row (`{label}`) sits above {below} trailing non-data row(s) and \
                 was read as data, so any sum() over this file double-counts it; add \
                 drop_rows_matching to the sidecar to remove it"
            ),
        );
    }
}

/// Does the file's last line look like a summary row? Returns the number of
/// trailing rows to skip (0 or 1).
///
/// The label alone is not evidence: `subsector = "total"` is a routine
/// category in some exports, and dropping the last row because of it
/// silently deleted a real record (2026-09-03 corpus audit). A summary row
/// is a row whose label is EXCEPTIONAL — it appears in the last row and
/// (almost) nowhere else in that column. `sampled` is that column's values
/// over the sampled rows — callers should pass [`footer_sample_rows`] (head
/// *and* tail), not a head-only probe table: a probe never reaching the tail
/// would report 0 occurrences for a label that in fact recurs there, and
/// wrongly corroborate it. Bounded by the sample, so a label repeating only
/// past the sample's window on both ends goes uncorroborated — the same
/// bound every other sniffer heuristic accepts.
fn footer_rows(last_line: Option<&str>, delimiter: Option<char>, sampled: &[Vec<String>]) -> u32 {
    let Some(line) = last_line else { return 0 };
    let field_re = regex::Regex::new(FOOTER_FIELD).expect("static regex");
    // The label is not always in the first column: `2025-12-31,Total,,14337.00`
    // is a perfectly ordinary summary row, so every field is tested — but only
    // for an exact match.
    let matched_field = match delimiter {
        Some(d) => line
            .split(d)
            .enumerate()
            .find(|(_, f)| field_re.is_match(f.trim().trim_matches('"'))),
        None => None,
    };
    let corroborated = matched_field
        .map(|(idx, value)| column_occurrences(sampled, idx, &footer_key(value)) <= 1)
        .unwrap_or(false);
    let line_re = regex::Regex::new(FOOTER_LINE).expect("static regex");
    u32::from(corroborated || (delimiter.is_none() && line_re.is_match(line)))
}

/// A cell that leads a legend/footnote line rather than a data row: "Legend",
/// "Note", "Notes", "Footnote(s)", "Source(s)" — optionally pluralised, and
/// tested against the whole cell so a real value that merely starts with one
/// of these words (a company called "Source Data AG") is not caught by it.
const PROSE_LEAD: &str = r"(?i)^(legend|note|notes|footnote|source)s?\b";

/// A trailing block of legend/footnote rows, the multi-row shape a single
/// summary-row footer check (`footer_rows`, `footer_row_cells`) cannot see.
///
/// Two phases, deliberately separate. First, find the block's *extent* by
/// walking backwards from the last row while each row is blank or
/// under-width (fewer populated cells than the table) — nothing about
/// whether it *reads* like prose. A real legend commonly has a short line
/// buried between two long ones ("5) Only for CY 2010...", audited from
/// `ttb_brewery_size_2011/2017/2018.xlsx`): it is under-width like its
/// neighbours, but well under the 40-character prose bar, and a first
/// version of this detector that required every row in the walk to look
/// like prose stopped dead at that line and never reached 2 qualifying
/// rows. Second, only *within* that block, require at least two rows that
/// actually read as prose (long free text with a space, or a
/// legend/footnote lead-in) before raising the doubt — a couple of stray
/// blank or short under-width rows must not trip it on their own; that is
/// still `footer_rows`'s territory. Returns the block's total row count
/// (for the `skip_rows` tail suggestion) and the (1-based) row number the
/// block starts at.
///
/// Second, decide whether the block *is* a legend, and this is where the
/// looseness of phase one has to be paid back. The walk stops only at a
/// full-width row, so on a table whose rows are mostly sparse it runs clear
/// to the top: `Electricity_generation_statistics_2019.xlsx` was reported as
/// "475 trailing rows" over a 475-row table, advising a `skip_rows` tail
/// that would have deleted every row. Two gates close that. A block starting
/// at the first row has no data above it and is trailing nothing. And prose
/// must be a real share of the block's non-empty rows — a legend is mostly
/// legend, whereas a span holding eight legend lines among 475 data rows is
/// the table, reached by accident.
fn trailing_prose_block(rows: &[Vec<String>], width: usize) -> Option<(usize, usize)> {
    if width == 0 {
        return None;
    }
    let lead_re = regex::Regex::new(PROSE_LEAD).expect("static regex");
    let is_prose = |cell: &str| (cell.len() > 40 && cell.contains(' ')) || lead_re.is_match(cell);

    let mut block_start = rows.len();
    for (i, row) in rows.iter().enumerate().rev() {
        let populated = row.iter().filter(|c| !c.trim().is_empty()).count();
        if populated < width {
            block_start = i;
        } else {
            break;
        }
    }
    // A block with nothing above it is not trailing anything: the walk ran
    // clear to the top of a table whose rows are simply sparse. Claiming it
    // is a legend advises deleting the entire dataset.
    if block_start == 0 {
        return None;
    }
    let block = &rows[block_start..];
    if block.len() < 2 {
        return None;
    }

    let non_empty = block
        .iter()
        .filter(|row| row.iter().any(|c| !c.trim().is_empty()))
        .count();
    let prose_rows = block
        .iter()
        .filter(|row| {
            let first_cell = row.iter().map(|c| c.trim()).find(|c| !c.is_empty());
            first_cell.is_some_and(is_prose)
        })
        .count();
    // Prose must be a real share of the block, not two lines lost inside it.
    // A legend is mostly legend; a span where prose is a small minority is
    // the table itself, reached because its rows happen to be sparse.
    if prose_rows >= 2 && prose_rows * 3 >= non_empty {
        Some((block.len(), block_start + 1))
    } else {
        None
    }
}

/// The promoted header, found again as a data row further down the file —
/// several exports concatenated together without stripping the repeats.
/// Case- and whitespace-folded, so trivial spacing differences don't hide a
/// real repeat. Returns the count and the (1-based) row number of the first
/// occurrence.
///
/// This is the sniff-time signal, working only from the sample; the
/// definitive, whole-file version (which also removes the rows, because by
/// then it is proven rather than merely likely) is
/// [`crate::stream::verify`]'s `repeated_header_rows`, applied in
/// [`verify_types`].
fn repeated_header_rows(header: &[String], rows: &[Vec<String>]) -> Option<(usize, usize)> {
    let fold = |cells: &[String]| -> Vec<String> {
        cells.iter().map(|c| c.trim().to_lowercase()).collect()
    };
    let header_key = fold(header);
    let mut count = 0usize;
    let mut first_row_number = 0usize;
    for (i, row) in rows.iter().enumerate() {
        if fold(row) == header_key {
            count += 1;
            if first_row_number == 0 {
                first_row_number = i + 1;
            }
        }
    }
    if count >= 1 {
        Some((count, first_row_number))
    } else {
        None
    }
}

/// Add doubts for the two multi-row shapes above — a trailing legend/footnote
/// block and a header repeated mid-file — on the fully-transformed probe
/// table (after header promotion, if any). Shared by the delimited and Excel
/// sheet sniffers, since both hand this function the same shape of table.
///
/// Neither check removes a row: the sniffer's job is to notice and say so,
/// never to guess which rows are safe to drop. A human decides with
/// `skip_rows` or `drop_rows_matching` in the sidecar.
fn note_trailing_blocks(table: &RawTable, doubts: &mut Doubts) {
    let width = table.width();
    if let Some((n, first_row)) = trailing_prose_block(&table.rows, width) {
        doubts.add(
            0.3,
            format!(
                "{n} trailing row(s) starting at row {first_row} look like a legend or \
                 footnote block rather than data, and were read as rows; if so, add \
                 skip_rows (tail = {n}) or drop_rows_matching to the sidecar"
            ),
        );
    }
    if let Some(header) = table.header.as_ref() {
        if let Some((n, first_row)) = repeated_header_rows(header, &table.rows) {
            doubts.add(
                0.3,
                format!(
                    "the header row repeats {n} time(s) further down the file, starting at \
                     row {first_row}; the file looks like several exports concatenated \
                     together. Add drop_rows_matching to the sidecar to remove them"
                ),
            );
        }
    }
}

enum HeaderVerdict {
    Present,
    /// No header, and the first row does not look like one either.
    Absent,
    /// No header found, but the first row is a full row of distinct labels.
    /// Reading it as data may be right (a headerless export) or may be a
    /// missed header — and a missed header silently sums a year column as if
    /// it were money. Neither answer is safe enough to ship quietly.
    AbsentButSuspicious,
}

/// Would the first row make a plausible header for the rows below it?
///
/// The test is comparative rather than absolute: a header is a row that is
/// *unlike* the data under it. Asking instead whether any header cell looks
/// numeric misjudges the very common case of a column literally named
/// `2025`, and pushes the real header row into the data.
fn header_verdict(rows: &[Vec<String>]) -> HeaderVerdict {
    let Some(first) = rows.first() else {
        return HeaderVerdict::Absent;
    };
    let width = first.len();
    if width == 0 {
        return HeaderVerdict::Absent;
    }
    let named = first.iter().filter(|c| !c.trim().is_empty()).count();
    if named * 2 < width {
        return HeaderVerdict::Absent; // mostly blank: not a header
    }

    if rows.len() == 1 {
        // A file with a header and no data rows still has a header — but a
        // single-column, single-row file has exactly one datum. Promoting it
        // returns an EMPTY table from a file that plainly has content, which
        // is worse than any naming (2026-09-03 corpus audit:
        // workflows-version.txt, one line, "1.0.1").
        let unique = {
            let mut s = std::collections::HashSet::new();
            first.iter().all(|c| s.insert(c.trim().to_ascii_lowercase()))
        };
        let texty = first.iter().all(|c| c.trim().is_empty() || !looks_scalar(c));
        return if unique && texty && named == width && width > 1 {
            HeaderVerdict::Present
        } else {
            HeaderVerdict::Absent
        };
    }

    let mut evidence = 0usize;
    let mut against = 0usize;
    for c in 0..width {
        let body: Vec<&str> = rows
            .iter()
            .skip(1)
            .take(50)
            .filter_map(|r| r.get(c))
            .map(|s| s.as_str())
            .filter(|v| !is_na(v))
            .collect();
        if body.is_empty() {
            continue;
        }
        let body_scalar = body.iter().all(|v| looks_scalar(v));
        if !body_scalar {
            continue;
        }
        let head_cell = first.get(c).map(|s| s.as_str()).unwrap_or("");
        if looks_scalar(head_cell) {
            // A wide report names its value columns after periods — `2024`,
            // `Q1`, `Jan`. Those are scalars, so counting them against a
            // header loses the header of every pivot table there is.
            if looks_like_period_label(head_cell) && !body.iter().any(|v| looks_like_period_label(v))
            {
                evidence += 1;
            } else {
                against += 1;
            }
        } else if !head_cell.trim().is_empty() {
            evidence += 1;
        }
    }
    if evidence > 0 && evidence >= against {
        return HeaderVerdict::Present;
    }
    let unique = {
        let mut s = std::collections::HashSet::new();
        first.iter().all(|c| s.insert(c.trim().to_ascii_lowercase()))
    };
    if evidence == 0 && against == 0 {
        // An all-text table: a header is the row whose cells are all distinct
        // labels. With ONE column that test is vacuous — a single cell is
        // trivially "all distinct" — and promoting on it consumed a record
        // from a list of file paths (2026-09-03 corpus audit). A one-column
        // all-text list offers no way to tell a header from its data.
        if unique && named == width && width > 1 {
            return HeaderVerdict::Present;
        }
    }
    // Only suspicious if the row *reads* like labels: at least one cell that
    // is not a number. A table of bare numbers with no header is an ordinary
    // shape and must not be second-guessed.
    let has_a_label = first.iter().any(|c| !c.trim().is_empty() && !looks_scalar(c));
    if unique && named == width && against > 0 && has_a_label {
        return HeaderVerdict::AbsentButSuspicious;
    }
    HeaderVerdict::Absent
}

/// Does this cell name a period rather than measure one? Year, quarter,
/// half, month name, or `2025-01` — the labels a wide report puts above its
/// value columns.
fn looks_like_period_label(v: &str) -> bool {
    let t = v.trim();
    if t.is_empty() {
        return false;
    }
    if let Ok(y) = t.parse::<i32>() {
        return (1900..=2100).contains(&y);
    }
    let low = t.to_ascii_lowercase();
    if regex::Regex::new(r"^(q[1-4]|[hs][12]|kw ?\d{1,2}|\d{4}[-/](0[1-9]|1[0-2]))$")
        .expect("static regex")
        .is_match(&low)
    {
        return true;
    }
    const MONTHS: &[&str] = &[
        "jan", "feb", "mar", "mär", "apr", "may", "mai", "jun", "jul", "aug", "sep", "oct",
        "okt", "nov", "dec", "dez",
    ];
    MONTHS.iter().any(|m| low.starts_with(m)) && low.len() <= 12
}

/// Numbers, dates and booleans: the things a header cell is usually not.
fn looks_scalar(v: &str) -> bool {
    let t = v.trim();
    if t.is_empty() {
        return false;
    }
    if numfmt::infer(&[t]).is_some() {
        return true;
    }
    for f in DATE_FORMATS {
        if NaiveDate::parse_from_str(t, f).is_ok() {
            return true;
        }
    }
    matches!(
        t.to_ascii_lowercase().as_str(),
        "true" | "false" | "ja" | "nein" | "yes" | "no"
    )
}

/// Prefix of the note the auto-drop writes.
///
/// `fit` carries this note into a fitted spec and the CLI prints it, so the
/// wording is a contract between three files rather than prose. A spec that
/// silently removes rows is the failure this project exists to prevent, and
/// the note is the only place it says so.
pub const DROPPED_NOTE: &str = "dropped ";

pub(crate) const NA_TOKENS: &[&str] = &[
    "", "na", "n/a", "null", "none", "nil", "-", "–", "—", "#n/a", "#na", "nan", "k.a.", "keine",
];

pub(crate) fn is_na(v: &str) -> bool {
    NA_TOKENS.contains(&v.trim().to_ascii_lowercase().as_str())
}

/// Date formats the sniffer will consider, in preference order. ISO first
/// because it is unambiguous; day-first before month-first because a
/// genuinely ambiguous `03/04/2025` is far more often the fourth of March
/// than the third of April outside the United States — and either way the
/// ambiguity is reported rather than hidden.
pub(crate) const DATE_FORMATS: &[&str] = &[
    "%Y-%m-%d",
    "%d.%m.%Y",
    "%Y/%m/%d",
    "%d/%m/%Y",
    "%m/%d/%Y",
    "%d-%m-%Y",
    "%Y%m%d",
];

pub(crate) const TS_FORMATS: &[&str] = &[
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%dT%H:%M:%S%.f",
    "%d.%m.%Y %H:%M:%S",
    "%d.%m.%Y %H:%M",
    "%Y-%m-%d %H:%M",
];

struct TypeGuess {
    dtype: DType,
    parse: ValueParsing,
    penalty: f32,
    note: Option<String>,
}

fn guess_columns(
    header: &[String],
    body: &[&Vec<String>],
    doubts: &mut Doubts,
    money_columns: &std::collections::HashSet<usize>,
) -> (Vec<ColumnSpec>, Vec<usize>) {
    let mut names: Vec<String> = header.iter().map(|h| sanitize(h)).collect();
    dedupe(&mut names);
    let mut probe_empty = Vec::new();
    let mut empty: Vec<String> = Vec::new();
    let columns: Vec<ColumnSpec> = header
        .iter()
        .enumerate()
        .map(|(i, original)| {
            let values: Vec<&str> = body
                .iter()
                .filter_map(|r| r.get(i))
                .map(|s| s.as_str())
                .collect();
            // Every value the probe saw for this column was null/NA (or there
            // were none): the probe has no opinion on this column's type, as
            // opposed to having looked and found text. That distinction is
            // lost the moment `guess_type` returns `Utf8` either way, so it
            // is captured here, before it disappears.
            if values.iter().all(|v| is_na(v.trim())) {
                probe_empty.push(i);
            }
            let name = names[i].clone();
            let g = guess_type(&values, &name, money_columns.contains(&i));
            if let Some(n) = g.note {
                doubts.add(g.penalty, format!("column `{name}`: {n}"));
            } else if g.penalty > 0.0 {
                doubts.penalty += g.penalty;
            }
            let shape_note = match g.dtype {
                DType::Utf8 => percent_note(&values, &name),
                DType::Int64 => serial_date_note(&values, &name),
                _ => None,
            };
            if let Some(n) = shape_note {
                doubts.note(n);
            }
            // A spacer column — usually `col_7`, from a trailing delimiter or
            // a blank sheet column inside the used range. Still emitted, so a
            // spec nobody edited reads exactly as before; the note after the
            // loop says how to drop it, since `columns` is the only projection.
            if !body.is_empty() && values.iter().all(|v| v.trim().is_empty()) {
                empty.push(format!("{} (`{name}`)", i + 1));
            }
            ColumnSpec {
                // `source` is the post-transform header name, verbatim: this
                // is the guarantee that it resolves.
                source: if &name == original { None } else { Some(original.clone()) },
                name,
                dtype: g.dtype,
                nullable: true,
                parse: g.parse,
                pointer: None,
            }
        })
        .collect();
    // One note, however many: a list is read at a glance, a note per
    // spacer column is noise.
    match empty.len() {
        0 => {}
        n if n == columns.len() => doubts.note("every column is empty in every sampled row"),
        1 => doubts.note(format!(
            "column {} is empty in every sampled row; omit it from `columns` to drop it",
            empty[0]
        )),
        n => doubts.note(format!(
            "columns {} and {} are empty in every sampled row; omit them from `columns` to \
             drop them",
            empty[..n - 1].join(", "),
            empty[n - 1]
        )),
    }
    (columns, probe_empty)
}

/// A column of `45%`-shaped values: say what the two declarations would make
/// of it, and decide nothing.
///
/// `45%` is 45 to `parse_number` and 0.45 to a spreadsheet, and both are
/// defensible readings of the same text, so the column stays text with its
/// confidence untouched — a note, never a type. Every non-missing sampled
/// value has to be a number (`numfmt::infer`, the same shape test every
/// numeric column passes) followed by `%`, optionally after a space; one
/// value without the sign and this is not a column of percentages.
fn percent_note(values: &[&str], name: &str) -> Option<String> {
    let sample: Vec<&str> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| !is_na(v))
        .take(TYPE_SAMPLE)
        .collect();
    let bodies: Vec<&str> = sample
        .iter()
        .map(|v| v.strip_suffix('%').map(|b| b.strip_suffix(' ').unwrap_or(b)))
        .collect::<Option<_>>()?;
    if bodies.iter().any(|b| b.is_empty() || b.ends_with(char::is_whitespace)) {
        return None;
    }
    let fmt = numfmt::infer(&bodies)?;
    if fmt.ambiguous {
        // `1,250%` is 1250 or 1.25 before it is a percentage at all, so no
        // number is quoted for either reading until a separator is declared.
        return Some(format!(
            "column `{name}` looks like percentages (e.g. `{:?}`), but `{}` could be a \
             thousands separator or a decimal point here: declare `decimal_separator` or \
             `thousands_separator`, and then `strip = \"%\"` reads the number as written and \
             `strip` with `decimal_shift = -2` reads it as a fraction — the file does not say \
             which is meant",
            sample[0],
            fmt.thousands.or(fmt.decimal).unwrap_or('.')
        ));
    }
    // The example in the note is the column's own first value, read both
    // ways, on the plain spelling of that number — what `strip` leaves once
    // the separators are applied, and what `decimal_shift` then moves.
    let plain: String = bodies[0]
        .chars()
        .filter(|c| Some(*c) != fmt.thousands)
        .map(|c| if Some(c) == fmt.decimal { '.' } else { c })
        .collect();
    Some(format!(
        "column `{name}` looks like percentages (e.g. `{:?}`): `strip = \"%\"` reads {plain}; \
         with `strip` and `decimal_shift = -2` it reads {} — the file does not say which is \
         meant",
        sample[0],
        crate::engine::shift_decimal_point(&plain, -2)
    ))
}

/// The band a spreadsheet serial date has to fall in to be noted: 25,000 is
/// 1968-06-11 and 60,000 is 2064-04-08. Narrow on purpose — a column of
/// integers is a column of integers, and the name has to agree too.
const SERIAL_DATE_BAND: std::ops::RangeInclusive<i64> = 25_000..=60_000;

/// Day 0 of the 1900 date system as every spreadsheet counts it.
///
/// Excel numbers 1900-01-01 as day 1 and then counts the 29th of February
/// 1900 that never existed (Lotus 1-2-3's bug, kept for compatibility), so
/// from serial 61 on the true origin is 1899-12-30. Serial 60 is the phantom
/// leap day and nothing below 61 maps through this origin — which is why the
/// band's 25,000 floor makes the arithmetic exact rather than off by one.
fn serial_origin() -> NaiveDate {
    NaiveDate::from_ymd_opt(1899, 12, 30).expect("1899-12-30 is a date")
}

/// Does a (sanitized, `_`-separated) column name read like a date?
///
/// By token, not by substring: a token that is, or ends with, a date word
/// (`datum`, `buchungsdatum`, `stichtag`, `order_date`) — never one that
/// merely contains it (`stage`, `timeout`). A token saying the column counts
/// or identifies something vetoes it, so `birthday_id`, `update_count`,
/// `timeout_ms` and `runtime_s` are not dates.
fn date_like_name(name: &str) -> bool {
    const DATE_WORDS: &[&str] = &["date", "datum", "day", "tag", "zeit", "time", "fecha", "jour"];
    const VETO: &[&str] = &["id", "count", "ms", "s", "sec", "nr", "n"];
    let lower = name.to_lowercase();
    let tokens: Vec<&str> = lower.split('_').filter(|t| !t.is_empty()).collect();
    !tokens.iter().any(|t| VETO.contains(t))
        && tokens.iter().any(|t| DATE_WORDS.iter().any(|w| t.ends_with(w)))
}

/// An integer column that may be spreadsheet serial dates: say what the
/// first value would be as one, and convert nothing.
///
/// A CSV exported from a spreadsheet writes a date cell whose format was lost
/// as its serial, `45000`, which types perfectly as an integer and is
/// 2023-03-15. Both halves of the evidence are needed — every non-missing
/// sampled value in [`SERIAL_DATE_BAND`] and a header that reads like a date —
/// and even then it is a note: an order number in that range under a column
/// called `tag` is not a date, and only a person knows. The note names the
/// declaration that reads it — `epoch = "excel_days"` in a sidecar,
/// `OPTIONS(epoch = 'excel_days')` in a target — and `tests/regression.rs`
/// runs it.
fn serial_date_note(values: &[&str], name: &str) -> Option<String> {
    if !date_like_name(name) {
        return None;
    }
    let ints: Vec<i64> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| !is_na(v))
        .take(TYPE_SAMPLE)
        .map(|v| v.parse::<i64>().ok())
        .collect::<Option<_>>()?;
    if ints.is_empty() || !ints.iter().all(|n| SERIAL_DATE_BAND.contains(n)) {
        return None;
    }
    let first = ints[0];
    let date = serial_origin() + chrono::Duration::days(first);
    Some(format!(
        "column `{name}` holds integers like {first}; as spreadsheet serial days that is {date} \
         — if these are dates, declare it: in the sidecar type = \"date\", format = \"%s\", \
         epoch = \"excel_days\"; in a target OPTIONS(epoch = 'excel_days') on a DATE column"
    ))
}

/// Words that mean "this column is money" in the languages these files come
/// in. Crude, but it is the strongest signal available and it is right there
/// in the header — and being wrong costs an exact type where a float would
/// have done, not a wrong number.
fn looks_monetary(name: &str) -> bool {
    const WORDS: &[&str] = &[
        "umsatz", "betrag", "preis", "kosten", "saldo", "wert", "summe", "brutto", "netto",
        "mwst", "steuer", "gebuehr", "honorar", "lohn", "gehalt", "rechnung", "zahlung",
        "guthaben", "erloes", "aufwand", "ertrag", "amount", "price", "cost", "total",
        "revenue", "sales", "balance", "fee", "salary", "payment", "invoice", "charge",
        "credit", "debit", "tax", "subtotal", "montant", "prix", "solde", "chf", "eur",
        "usd", "gbp", "cash", "budget",
    ];
    let n = name.to_ascii_lowercase();
    WORDS.iter().any(|w| n.contains(w))
}

/// The words of the layout note a draft looks for.
pub const WIDE_LAYOUT: &str = "laid out for reading rather than analysis";

/// Notice a table whose *header* holds values and whose first column holds
/// names — `Kennzahl | 2021 | 2022 | 2023` over `Umsatz | 100 | 120 | 140`.
///
/// Deliberately does not try to say which of the two cures applies. The
/// signature of a transposed report and of an ordinary wide report are the
/// same — period labels across the top, entity labels down the side — and what
/// separates them is what the rows *mean*, which the file does not say. So the
/// note names both operators and lets a person choose.
fn note_reading_layout(table: &RawTable, doubts: &mut Doubts) {
    let Some(header) = table.header.as_deref() else { return };
    if header.len() < 3 || table.rows.is_empty() {
        return;
    }
    let periods = header.iter().skip(1).filter(|h| looks_like_period_label(h)).count();
    if periods < 2 || periods + 1 < header.len() {
        return;
    }
    // The first column has to be labels, not more values, or this is just a
    // table that happens to start with a period column.
    let labelled = table
        .rows
        .iter()
        .filter_map(|r| r.first())
        .filter(|v| !v.trim().is_empty())
        .all(|v| !looks_scalar(v));
    if !labelled {
        return;
    }
    doubts.add(
        0.05,
        format!(
            "the header is {periods} period label(s) and the first column holds names: this \
             file is {WIDE_LAYOUT}. `unpivot` reads it into long \
             form as it stands; `transpose` (before promote_header) reads it the other way \
             round, if its variables are the ones running down the first column"
        ),
    );
}

/// Does this sample look like numbers whose sign is written as a marker —
/// `(1,234.50)` or `1234.50-`? Returns the convention's name, or `None` if
/// nothing is marked, two conventions are mixed (so neither is *the*
/// convention), or the marked values are not numbers underneath.
///
/// Deliberately only ever a *note*. A bracket means minus in a ledger and a
/// footnote reference in a statistical yearbook, and the file does not say
/// which — so this reports the shape and leaves the reading to a human.
fn accounting_shape(sample: &[&str]) -> Option<&'static str> {
    let mut kind: Option<&'static str> = None;
    let mut marked = 0usize;
    let mut bodies: Vec<&str> = Vec::with_capacity(sample.len());
    for v in sample {
        let t = v.trim();
        // Both slices cut on ASCII bytes we just matched, so they are on
        // character boundaries whatever else the value contains.
        let (k, body) = if t.len() > 2 && t.starts_with('(') && t.ends_with(')') {
            (Some("parentheses"), t[1..t.len() - 1].trim())
        } else if t.len() > 1 && t.ends_with('-') {
            (Some("trailing_minus"), t[..t.len() - 1].trim_end())
        } else {
            (None, t)
        };
        if let Some(k) = k {
            match kind {
                None => kind = Some(k),
                Some(prev) if prev != k => return None,
                _ => {}
            }
            marked += 1;
        }
        bodies.push(body);
    }
    if marked == 0 {
        return None;
    }
    numfmt::infer(&bodies).and(kind)
}

/// The type the sniffer would give a column holding `values`, over all of
/// them rather than the first [`TYPE_SAMPLE`]: `tdy draft` collects one leaf
/// per document across a pile, and a type that only the first five hundred
/// documents support would refuse the five-hundred-and-first at fit time.
/// Guessed in sample-sized chunks of the non-missing values and widened with
/// `widen` across chunks, so each chunk is judged exactly as a sniff judges
/// a column. `None` when no value is present at all.
pub(crate) fn guess_dtype_all(
    values: &[&str],
    name: &str,
    mut widen: impl FnMut(&DType, &DType) -> DType,
) -> Option<DType> {
    let present: Vec<&str> = values.iter().map(|v| v.trim()).filter(|v| !is_na(v)).collect();
    present
        .chunks(TYPE_SAMPLE)
        .map(|chunk| guess_type(chunk, name, false).dtype)
        .reduce(|a, b| widen(&a, &b))
}

fn guess_type(values: &[&str], name: &str, currency_formatted: bool) -> TypeGuess {
    let sample: Vec<&str> = values
        .iter()
        .map(|v| v.trim())
        .filter(|v| !is_na(v))
        .take(TYPE_SAMPLE)
        .collect();

    let na_seen: Vec<String> = {
        let mut seen = std::collections::BTreeSet::new();
        for v in values.iter().take(TYPE_SAMPLE * 2) {
            let t = v.trim();
            if !t.is_empty() && is_na(t) {
                seen.insert(t.to_string());
            }
        }
        seen.into_iter().collect()
    };

    let text = |note: Option<String>, penalty: f32| TypeGuess {
        dtype: DType::Utf8,
        // Deliberately no auto na_values on a text column: "NA" is Namibia,
        // "-" is a valid label, and nulling a real string is data loss that
        // no later step can undo. Typed columns below do get them, because
        // there the token cannot be a value.
        parse: ValueParsing::default(),
        penalty,
        note,
    };

    if sample.is_empty() {
        return text(None, 0.0);
    }
    // Before anything tries to parse these as numbers, because they will not
    // parse and the reason is worth saying: the sign is written as a marker.
    if let Some(kind) = accounting_shape(&sample) {
        return text(
            Some(format!(
                "kept as text: the values are written like accounting negatives; if that \
                 is what they are, declare `negative = \"{kind}\"` on this column — \
                 stripping the marker instead would read them as positive"
            )),
            0.1,
        );
    }
    let with_na = |mut p: ValueParsing| {
        // The *whole* vocabulary, not only the tokens this sample happened to
        // contain. A column typed as a number, date or boolean cannot have
        // "NA" as a value — that is the argument the text branch above turns
        // down, and it does not depend on where in the file the token sits.
        //
        // Declaring only what was seen made the same file behave two ways: a
        // real 119k-row export (datascience-box `hotels.csv`) types `children`
        // as an integer from its first 500 rows and then dies at row 40,601 on
        // an `NA`, while the identical file with that `NA` near the top reads
        // fine. Inconsistency is worse than either answer, and this is the
        // answer the code already gave whenever it happened to look.
        p.na_values = NA_TOKENS.iter().map(|t| t.to_string()).collect();
        p.na_values.retain(|t| !t.is_empty());
        // ...except where the column's own vocabulary claims the token. Only
        // booleans have one, and `spec::validate` refuses a spec where the two
        // overlap, because the executor resolves the tie as "missing" and a
        // declared FALSE would vanish.
        p.na_values.retain(|t| {
            !p.true_values.iter().chain(p.false_values.iter()).any(|b| b.eq_ignore_ascii_case(t))
        });
        p
    };
    // Kept for the note below: what this file actually contained.
    let _ = &na_seen;

    // Integers, but only where nothing is lost by calling them integers.
    if numfmt::all_integral(&sample) {
        if sample.iter().any(|v| numfmt::has_significant_leading_zero(v)) {
            return text(
                Some("kept as text: the leading zeros are part of the value".into()),
                0.0,
            );
        }
        if !sample.iter().all(|v| numfmt::fits_i64(v)) {
            return text(
                Some("kept as text: values do not fit in a 64-bit integer".into()),
                0.0,
            );
        }
        return TypeGuess {
            dtype: DType::Int64,
            parse: with_na(ValueParsing::default()),
            penalty: 0.0,
            note: None,
        };
    }

    // Numbers with separators: the convention has to be *proved*, not tried.
    if let Some(fmt) = numfmt::infer(&sample) {
        let mut parse = with_na(ValueParsing {
            thousands_separator: fmt.thousands,
            decimal_separator: fmt.decimal,
            ..Default::default()
        });
        let scales: Vec<usize> = sample
            .iter()
            .map(|v| numfmt::frac_digits_with(v, fmt.decimal, fmt.thousands))
            .collect();
        let max_scale = scales.iter().copied().max().unwrap_or(0);
        let consistent = scales.iter().all(|s| *s == max_scale);
        // Money goes to an exact decimal; everything else stays a float.
        // Three signals, any of which is enough: it is grouped in thousands,
        // every value carries the same (small) number of decimals — how
        // formatted money is written — or the column is called something like
        // `betrag`, which catches the case where trailing zeros were dropped.
        let money_like = fmt.thousands.is_some()
            || (consistent && (1..=4).contains(&max_scale))
            || (looks_monetary(name) && (1..=4).contains(&max_scale));
        // The workbook's own cell format (read straight out of the xlsx zip
        // in `xlmoney`, since calamine 0.36 does not carry it) is stronger
        // evidence than any of the three heuristics above and does not need
        // `consistent` to agree with it: `render_cell`'s shortest-round-trip
        // Display drops a trailing zero (100000.10 -> "100000.1") or the
        // point on a whole number, which breaks `consistent` on money that
        // is otherwise perfectly clean — exactly PCA_Report_FY16Q3.xlsx's
        // defect. `max_scale` is still what makes this provably safe rather
        // than merely plausible: it is defined as the *widest* fractional
        // part any sampled value actually has, so parsing every one of them
        // at that scale never rounds a single digit away (`parse_decimal` in
        // `engine.rs` only rounds a value with *more* fractional digits than
        // the declared scale — never one with fewer or exactly that many).
        // `MAX_MONEY_SCALE` is a sanity backstop on that scale, not a
        // money-shaped one: see its own comment for why real currency cells
        // can legitimately need it to be generous.
        let currency_scale_ok = currency_formatted && !fmt.ambiguous && max_scale <= MAX_MONEY_SCALE;
        let note = if fmt.ambiguous {
            Some(format!(
                "{:?} could be a thousands separator or a decimal point here; read as a \
                 {} separator. Check this.",
                fmt.thousands.or(fmt.decimal).unwrap_or('.'),
                if fmt.thousands.is_some() { "thousands" } else { "decimal" }
            ))
        } else {
            None
        };
        let penalty = if fmt.ambiguous { 0.25 } else { 0.0 };

        if (money_like && max_scale <= 6) || currency_scale_ok {
            // Exact decimals: money must not go through binary floating point.
            // Precision 38 is the Decimal128 maximum, so there is no realistic
            // way for a later row to overflow it.
            // The scale comes from a sample, and a later row with more
            // fractional digits is rounded. That is a change to the data, so
            // it is always stated — not only when the sample disagreed with
            // itself.
            let n = Some(format!(
                "{}read as decimal({}){} — scale inferred from the first {} rows; any \
                 later value with more fractional digits is rounded half away from zero",
                note.map(|s| format!("{s} ")).unwrap_or_default(),
                max_scale,
                if currency_formatted { " (the cell format is currency)" } else { "" },
                TYPE_SAMPLE
            ));
            return TypeGuess {
                dtype: DType::Decimal { precision: 38, scale: max_scale as i8 },
                parse,
                penalty,
                note: n,
            };
        }
        // A float64 column reads the nearest double, which is the type's
        // nature — but not of a literal no double is: one of more than 17
        // significant digits, or an integer past 2^53 that is not exactly a
        // double. A column holding one is never float64. An integer past i64
        // stays text, as a column of them does; anything else is exact in
        // DECIMAL(38, s) when it fits.
        let shapes: Vec<(&str, numfmt::Shape)> = sample
            .iter()
            .filter_map(|v| numfmt::shape(v, fmt.decimal, fmt.thousands).map(|l| (*v, l)))
            .collect();
        if let Some((v, _)) = shapes.iter().find(|(_, l)| l.past_i64) {
            return text(
                Some(format!(
                    "kept as text: {v:?} is an integer past a 64-bit integer's range, which a \
                     float64 column would round"
                )),
                0.0,
            );
        }
        if let Some((v, _)) = shapes.iter().find(|(_, l)| l.float_unsafe()) {
            let reads = numfmt::float_reads_as(v, fmt.decimal, fmt.thousands);
            let widest = shapes.iter().map(|(_, l)| l.int_digits).max().unwrap_or(0);
            if widest + max_scale <= 38 {
                return TypeGuess {
                    dtype: DType::Decimal { precision: 38, scale: max_scale as i8 },
                    parse,
                    penalty,
                    note: Some(format!(
                        "read as decimal({max_scale}): {v:?} would read back from a float64 as \
                         {reads} — scale inferred from the first {TYPE_SAMPLE} rows; any later \
                         value with more fractional digits is rounded half away from zero"
                    )),
                };
            }
            return text(
                Some(format!(
                    "kept as text: {v:?} would read back from a float64 as {reads}, and the \
                     column does not fit decimal(38, s)"
                )),
                0.0,
            );
        }
        if fmt.thousands.is_none() && fmt.decimal.is_none() {
            parse.thousands_separator = None;
            parse.decimal_separator = None;
        }
        // A currency-formatted column that still did not qualify above is
        // not silently left unexplained: either the separator itself is
        // ambiguous, or the noisiest sampled value would need more than
        // `MAX_MONEY_SCALE` fractional digits to be held exactly. Forcing a
        // decimal here would mean guessing the wrong separator or rounding
        // a genuine value away — the one thing this whole feature must
        // never do — so the column is left exactly as it would have been
        // typed without the format hint, and the reason is said out loud.
        let note = if currency_formatted {
            let why = if fmt.ambiguous {
                "the decimal separator here is ambiguous, so a safe scale cannot be determined"
                    .to_string()
            } else {
                format!(
                    "its widest sampled value needs {max_scale} fractional digits to be held \
                     exactly — more consistent with float-64 noise already baked into the file \
                     (a spreadsheet formula's accumulated rounding error) than with money's \
                     usual 1-4 decimal places — above the {MAX_MONEY_SCALE}-digit limit for \
                     trusting that scale"
                )
            };
            Some(format!(
                "{}the cell format is currency, but {why}; kept as float64 rather than round a \
                 real value into a decimal",
                note.map(|s| format!("{s} ")).unwrap_or_default(),
            ))
        } else {
            note
        };
        return TypeGuess { dtype: DType::Float64, parse, penalty, note };
    }

    // Scientific notation: `1.5e10` is a number, and demoting the column to
    // text because of the exponent helps nobody.
    if sample.iter().any(|v| v.contains(['e', 'E']))
        && sample.iter().all(|v| v.trim().parse::<f64>().map(|f| f.is_finite()).unwrap_or(false))
    {
        // In the cast's own words: a literal a double overflows or
        // underflows is refused there, so it is not a float64 here.
        if let Some(v) = sample.iter().find(|v| {
            let x: f64 = v.trim().parse().unwrap_or(0.0);
            x == 0.0 && v.split(['e', 'E']).next().is_some_and(|m| m.bytes().any(|b| matches!(b, b'1'..=b'9')))
        }) {
            return text(Some(format!("kept as text: {v:?} is outside a double's range")), 0.0);
        }
        // DECIMAL cannot parse an exponent, so a literal no double is has no
        // exact home but text.
        if let Some(v) = sample.iter().find(|v| numfmt::shape(v, None, None).is_some_and(|l| l.float_unsafe())) {
            let reads = numfmt::float_reads_as(v, None, None);
            return text(
                Some(format!(
                    "kept as text: {v:?} would read back from a float64 as {reads}, and a decimal \
                     column cannot hold an exponent"
                )),
                0.0,
            );
        }
        return TypeGuess {
            dtype: DType::Float64,
            parse: with_na(ValueParsing::default()),
            penalty: 0.0,
            note: None,
        };
    }

    // Dates. Every format that fits the whole column is a candidate; more than
    // one means the column is genuinely ambiguous.
    let date_hits: Vec<&str> = DATE_FORMATS
        .iter()
        .copied()
        .filter(|f| {
            sample
                .iter()
                .all(|v| NaiveDate::parse_from_str(v, f).is_ok() && four_digit_year_ok(v, f))
        })
        .collect();
    if let Some(best) = date_hits.first() {
        let ambiguous = date_hits.len() > 1;
        return TypeGuess {
            dtype: DType::Date { format: (*best).into() },
            parse: with_na(ValueParsing::default()),
            penalty: if ambiguous { 0.25 } else { 0.0 },
            note: if ambiguous {
                Some(format!(
                    "date format is ambiguous ({} both fit); read as {best}",
                    date_hits.join(" and ")
                ))
            } else {
                None
            },
        };
    }

    for fmt in TS_FORMATS {
        if sample.iter().all(|v| NaiveDateTime::parse_from_str(v, fmt).is_ok()) {
            return TypeGuess {
                dtype: DType::Timestamp { format: (*fmt).into(), timezone: None },
                parse: with_na(ValueParsing::default()),
                penalty: 0.0,
                note: None,
            };
        }
    }

    // Booleans (only for non-numeric tokens; 0/1 stayed Int64 above).
    let truthy = ["true", "yes", "y", "ja", "wahr"];
    let falsy = ["false", "no", "n", "nein", "falsch"];
    if sample.iter().all(|v| {
        let l = v.to_ascii_lowercase();
        truthy.contains(&l.as_str()) || falsy.contains(&l.as_str())
    }) {
        return TypeGuess {
            dtype: DType::Bool,
            parse: with_na(ValueParsing::default()),
            penalty: 0.0,
            note: None,
        };
    }

    let note = if na_seen.is_empty() {
        None
    } else {
        Some(format!(
            "text column containing {:?}; add them to na_values by hand if they mean \
             \"missing\" rather than a literal value",
            na_seen
        ))
    };
    text(note, 0.0)
}

/// chrono's `%Y` accepts one to four digits, so `01/02/25` "parses" as the
/// year 25. A column of two-digit years must not be typed as a four-digit
/// one.
fn four_digit_year_ok(v: &str, format: &str) -> bool {
    if !format.contains("%Y") {
        return true;
    }
    v.chars()
        .collect::<Vec<_>>()
        .split(|c: &char| !c.is_ascii_digit())
        .any(|run| run.len() == 4)
}

pub(crate) fn sanitize(name: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in name.trim().chars() {
        let mapped: Option<String> = match ch {
            'ä' | 'Ä' => Some("ae".into()),
            'ö' | 'Ö' => Some("oe".into()),
            'ü' | 'Ü' => Some("ue".into()),
            'ß' => Some("ss".into()),
            'é' | 'è' | 'ê' | 'É' | 'È' | 'Ê' => Some("e".into()),
            'à' | 'á' | 'â' | 'À' | 'Á' | 'Â' => Some("a".into()),
            'ç' | 'Ç' => Some("c".into()),
            'ñ' | 'Ñ' => Some("n".into()),
            'ø' | 'Ø' => Some("o".into()),
            'å' | 'Å' => Some("a".into()),
            '²' => Some("2".into()),
            '³' => Some("3".into()),
            c if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase().to_string()),
            _ => None,
        };
        match mapped {
            Some(s) => {
                out.push_str(&s);
                prev_us = false;
            }
            None => {
                if !prev_us && !out.is_empty() {
                    out.push('_');
                    prev_us = true;
                }
            }
        }
    }
    let out = out.trim_end_matches('_').to_string();
    if out.is_empty() {
        "col".to_string()
    } else if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("c_{out}")
    } else {
        out
    }
}

fn dedupe(names: &mut [String]) {
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    for n in names.iter_mut() {
        if taken.insert(n.clone()) {
            continue;
        }
        let mut i = 2usize;
        loop {
            let cand = format!("{n}_{i}");
            if !taken.contains(&cand) {
                taken.insert(cand.clone());
                *n = cand;
                break;
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sniff_json_text(body: &str) -> Result<SniffResult> {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("doc.json");
        std::fs::write(&p, body).unwrap();
        sniff_json(&p, Limits::default())
    }

    /// A root object with no array anywhere was declined; it is one record.
    #[test]
    fn a_lone_object_is_read_as_one_record() {
        let r = sniff_json_text(r#"{"id":"ace","name":"Ace","games":{"nh":{"song":"K.K. Parade"}}}"#)
            .expect("one object is one record");
        assert!(
            matches!(r.spec.extraction, Extraction::Json { lines: false, pointer: None, record: true }),
            "{:?}",
            r.spec.extraction
        );
        let names: Vec<&str> = r.spec.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "games"]);
        assert!(
            r.spec.notes.iter().any(|n| n.contains("this document is one object and is read as one record")),
            "{:?}",
            r.spec.notes
        );
    }

    /// A root object holding arrays keeps today's reading — `messy()` on a
    /// document whose point is its `rows` array must not start returning one
    /// row — and the note names the other reading.
    #[test]
    fn an_object_with_an_array_keeps_the_array_and_names_the_record() {
        for body in [
            r#"{"meta":{"v":1},"rows":[{"a":1},{"a":2}]}"#,
            r#"{"rows":[{"a":1},{"a":2}],"more":[{"b":1}]}"#,
        ] {
            let r = sniff_json_text(body).unwrap();
            assert!(
                matches!(&r.spec.extraction, Extraction::Json { pointer: Some(p), record: false, .. } if p == "/rows"),
                "{body}: {:?}",
                r.spec.extraction
            );
            assert!(
                r.spec.notes.iter().any(|n| n.contains("or the document itself as one record (`record = true`)")),
                "{body}: {:?}",
                r.spec.notes
            );
        }
    }

    /// A root object whose only array is EMPTY is the ordinary "no results"
    /// export: zero records, not one. Reading the envelope as a record made
    /// `count(*)` 1. Declined, naming the empty array and the way to say the
    /// document is the record.
    #[test]
    fn an_object_whose_arrays_are_all_empty_is_declined() {
        let Err(e) = sniff_json_text(r#"{"status":"ok","count":0,"rows":[]}"#) else { panic!("zero records is not one record") };
        let m = format!("{e:#}");
        assert!(m.contains("`/rows` is an empty array") && m.contains("zero records"), "{m}");
        assert!(m.contains("record = true"), "{m}");
    }

    /// A map of records keyed by name reads as one row whose cells are JSON
    /// text. No value is wrong, so it is read, but never confidently.
    #[test]
    fn a_map_of_records_is_read_with_doubt() {
        let r = sniff_json_text(r#"{"ace":{"name":"Ace","n":1},"bob":{"name":"Bob","n":2}}"#).unwrap();
        assert!(r.confidence < 0.8, "{}", r.confidence);
        assert!(
            r.spec.notes.iter().any(|n| n.contains("every top-level value is an object")
                && n.contains("map of records keyed by `ace`, `bob`")),
            "{:?}",
            r.spec.notes
        );
        // One object-valued key beside scalars is an ordinary record.
        let r = sniff_json_text(r#"{"id":"ace","games":{"nh":{"song":"x"}}}"#).unwrap();
        assert!(r.confidence >= 0.8, "{}", r.confidence);
    }

    /// Beside an array that is read, an empty one is named too: it is zero
    /// records, and a person choosing between the readings should see it.
    #[test]
    fn an_empty_array_beside_the_one_read_is_named() {
        let r = sniff_json_text(r#"{"rows":[],"items":[{"a":1},{"a":2}]}"#).unwrap();
        assert!(r.spec.notes.iter().any(|n| n.contains("`/rows` is empty — zero records")), "{:?}", r.spec.notes);
    }

    /// A scalar document is still nothing tabular.
    #[test]
    fn a_scalar_document_is_still_declined() {
        assert!(sniff_json_text("3").is_err());
    }

    fn rows(v: &[&[&str]]) -> Vec<Vec<String>> {
        v.iter()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
            .collect()
    }

    #[test]
    fn a_column_literally_named_2025_does_not_defeat_header_detection() {
        let r = rows(&[
            &["Datum", "Umsatz", "2025"],
            &["2025-01-01", "10.5", "42"],
            &["2025-01-02", "11.5", "17"],
        ]);
        assert!(matches!(header_verdict(&r), HeaderVerdict::Present));
    }

    #[test]
    fn an_all_numeric_table_has_no_header() {
        let r = rows(&[&["1", "2"], &["3", "4"], &["5", "6"]]);
        assert!(matches!(header_verdict(&r), HeaderVerdict::Absent));
    }

    #[test]
    fn an_undecidable_first_row_is_flagged_rather_than_assumed() {
        // Customer numbers as column headers: not period labels, so nothing
        // proves this is a header — but reading it as data would sum 8001 as
        // if it were a measurement, so it must not pass quietly.
        let r = rows(&[
            &["kunde", "8001", "8002"],
            &["Ost", "10", "20"],
            &["West", "11", "21"],
        ]);
        assert!(matches!(header_verdict(&r), HeaderVerdict::AbsentButSuspicious));
    }

    #[test]
    fn a_header_only_file_still_has_a_header() {
        let r = rows(&[&["a", "b"]]);
        assert!(matches!(header_verdict(&r), HeaderVerdict::Present));
    }

    #[test]
    fn a_blank_cell_does_not_veto_a_header() {
        let r = rows(&[
            &["id", "", "value"],
            &["1", "x", "2"],
            &["3", "y", "4"],
        ]);
        assert!(matches!(header_verdict(&r), HeaderVerdict::Present));
    }

    #[test]
    fn decimal_comma_column_is_typed_as_a_decimal_comma_column() {
        let g = guess_type(&["1,5", "2,75", "10,25"], "v", false);
        assert_eq!(g.parse.decimal_separator, Some(','));
        assert_eq!(g.parse.thousands_separator, None);
    }

    #[test]
    fn money_becomes_an_exact_decimal_not_a_float() {
        let g = guess_type(&["1'234.50", "12'000.00"], "v", false);
        assert!(matches!(g.dtype, DType::Decimal { scale: 2, .. }));
        assert_eq!(g.parse.thousands_separator, Some('\''));
    }

    /// A double holds 17 significant digits. A column holding more, or an
    /// integer past i64, is never typed float64: it would be read rounded.
    #[test]
    fn a_value_a_double_cannot_hold_is_never_typed_float64() {
        // 19 significant digits: an exact decimal fits.
        let g = guess_type(&["1234567.891234567891", "0.005", "-0.25"], "x", false);
        assert_eq!(g.dtype, DType::Decimal { precision: 38, scale: 12 }, "{:?}", g.note);
        let note = g.note.unwrap();
        assert!(note.contains("1234567.891234567891") && note.contains("1234567.8912345679"), "{note}");
        // An integer past i64 beside a fraction stays text, as an
        // oversized integer column does.
        let g = guess_type(&["12345678901234567890123", "0.5"], "v", false);
        assert_eq!(g.dtype, DType::Utf8);
        let note = g.note.unwrap();
        assert!(note.contains("12345678901234567890123") && note.contains("64-bit"), "{note}");
        // Too many digits for DECIMAL(38, s): text.
        let forty = format!("{}.5", "9".repeat(39));
        let g = guess_type(&[&forty, "0.25"], "v", false);
        assert_eq!(g.dtype, DType::Utf8, "{:?}", g.note);
        // Leading zeros and trailing fractional zeros do not count.
        let g = guess_type(&["0.10", "1.50000000000000000000", "0.00000000000000000012345"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
    }

    /// A literal no double is — more than 17 significant digits, or an
    /// integer past 2^53 no double equals — keeps a column off float64.
    /// Within 17 digits a double reads the nearest value, which is what the
    /// type says.
    #[test]
    fn a_literal_no_double_is_keeps_a_column_off_float64() {
        // 2^53 + 1, written as an integer: no double is it.
        let g = guess_type(&["9007199254740993", "0.5"], "v", false);
        assert_eq!(g.dtype, DType::Decimal { precision: 38, scale: 1 }, "{:?}", g.note);
        assert!(g.note.as_deref().unwrap_or("").contains("9007199254740992"), "{:?}", g.note);
        // ...while 2^53 and 2^54 are doubles.
        for v in ["9007199254740992", "18014398509481984"] {
            assert_eq!(guess_type(&[v, "0.5"], "v", false).dtype, DType::Float64, "{v}");
        }
        // 17 digits is float64's ordinary nature: the nearest double.
        let g = guess_type(&["0.12345678901234567", "0.5"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
        // Trailing zeros, fractional or not, are not digits a double lacks:
        // 17 significant digits padded with zeros stays float64.
        let g = guess_type(&["25.6277582291650760000", "244.4194267184877000000"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
        // %.17g output: exactly the double its writer had.
        let g = guess_type(&["43.789593000000004", "0.21560000000000001"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
        // Exponent form a double cannot hold: DECIMAL cannot parse `e`.
        let g = guess_type(&["1.2345678901234567891e5", "2.5"], "v", false);
        assert_eq!(g.dtype, DType::Utf8, "{:?}", g.note);
        assert!(g.note.as_deref().unwrap_or("").contains("1.2345678901234567891e5"), "{:?}", g.note);
        // Machine-written shortest doubles (Python repr, JavaScript) stay.
        let g = guess_type(&["0.15084917392450192", "53.58820043066892", "-35233.45", "1.7976931348623157e308"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
        let g = guess_type(&["0.15084917392450192", "53.58820043066892", "-35233.45"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
        let g = guess_type(&["1.5e-7", "2.5e10", "6.02214076e23"], "v", false);
        assert_eq!(g.dtype, DType::Float64, "{:?}", g.note);
        // Outside a double's range, in the cast's words.
        let g = guess_type(&["1e-400", "2.5e3"], "v", false);
        assert_eq!(g.dtype, DType::Utf8);
        assert!(g.note.as_deref().unwrap_or("").contains("outside a double's range"), "{:?}", g.note);
    }

    /// i64's own bounds are in range; one past them is not.
    #[test]
    fn i64_bounds_beside_a_fraction_are_not_past_i64() {
        for v in ["-9223372036854775808", "9223372036854775807"] {
            let g = guess_type(&[v, "0.5"], "v", false);
            assert!(!g.note.as_deref().unwrap_or("").contains("64-bit"), "{v}: {:?}", g.note);
        }
        for v in ["-9223372036854775809", "9223372036854775808"] {
            let g = guess_type(&[v, "0.5"], "v", false);
            assert_eq!(g.dtype, DType::Utf8, "{v}");
            assert!(g.note.as_deref().unwrap_or("").contains("64-bit"), "{v}: {:?}", g.note);
        }
    }

    #[test]
    fn plain_measurements_stay_floats() {
        let g = guess_type(&["1.23456", "2.5", "0.000001"], "v", false);
        assert_eq!(g.dtype, DType::Float64);
        // Uneven decimals with a non-monetary name: a score, not a price.
        let g = guess_type(&["3.5", "1.25", "2.0"], "score", false);
        assert_eq!(g.dtype, DType::Float64);
    }

    #[test]
    fn a_money_column_that_dropped_its_trailing_zeros_is_still_money() {
        // Same values, but the header says what they are.
        let g = guess_type(&["10.5", "10.50", "12"], "betrag_chf", false);
        assert!(matches!(g.dtype, DType::Decimal { scale: 2, .. }), "{:?}", g.dtype);
        let g = guess_type(&["10.5", "10.50", "12"], "score", false);
        assert_eq!(g.dtype, DType::Float64);
    }

    #[test]
    fn a_pivot_tables_year_columns_do_not_defeat_header_detection() {
        let r = rows(&[
            &["Region", "2023", "2024"],
            &["Ost", "1200.50", "1300.00"],
            &["West", "990.25", "1500.75"],
        ]);
        assert!(matches!(header_verdict(&r), HeaderVerdict::Present));
    }

    #[test]
    fn period_labels_are_recognised() {
        assert!(looks_like_period_label("2024"));
        assert!(looks_like_period_label("Q1"));
        assert!(looks_like_period_label("Jan"));
        assert!(looks_like_period_label("2025-01"));
        assert!(!looks_like_period_label("1200"));
        assert!(!looks_like_period_label("Ost"));
        assert!(!looks_like_period_label("12.5"));
    }

    #[test]
    fn identifiers_keep_their_leading_zeros() {
        let g = guess_type(&["007", "0123", "0999"], "v", false);
        assert_eq!(g.dtype, DType::Utf8);
        let g = guess_type(&["8001", "3000"], "v", false);
        assert_eq!(g.dtype, DType::Int64);
    }

    #[test]
    fn oversized_integers_stay_text() {
        let g = guess_type(&["99999999999999999999", "99999999999999999998"], "v", false);
        assert_eq!(g.dtype, DType::Utf8);
    }

    #[test]
    fn unambiguous_dates_are_read_the_right_way_round() {
        let g = guess_type(&["13/02/2025", "01/02/2025"], "v", false);
        assert_eq!(g.dtype, DType::Date { format: "%d/%m/%Y".into() });
        assert_eq!(g.penalty, 0.0);
    }

    #[test]
    fn ambiguous_dates_are_flagged() {
        let g = guess_type(&["01/02/2025", "03/04/2025"], "v", false);
        assert!(matches!(g.dtype, DType::Date { .. }));
        assert!(g.penalty > 0.2);
        assert!(g.note.unwrap().contains("ambiguous"));
    }

    #[test]
    fn two_digit_years_are_not_dates() {
        let g = guess_type(&["01/02/25", "03/04/25"], "v", false);
        assert_eq!(g.dtype, DType::Utf8);
    }

    #[test]
    fn text_columns_do_not_get_automatic_na_tokens() {
        // "NA" is Namibia here, not a missing value.
        let g = guess_type(&["CH", "DE", "NA", "AT"], "v", false);
        assert_eq!(g.dtype, DType::Utf8);
        assert!(g.parse.na_values.is_empty());
    }

    #[test]
    fn typed_columns_do_get_na_tokens() {
        let g = guess_type(&["1", "n/a", "3"], "v", false);
        assert_eq!(g.dtype, DType::Int64);
        assert!(g.parse.na_values.contains(&"n/a".to_string()));
    }

    #[test]
    fn names_are_sanitised_including_uppercase_umlauts() {
        assert_eq!(sanitize("Änderung %"), "aenderung");
        assert_eq!(sanitize("Größe (m²)"), "groesse_m2");
        assert_eq!(sanitize("Umsatz (CHF)"), "umsatz_chf");
        assert_eq!(sanitize("2025"), "c_2025");
        assert_eq!(sanitize("  "), "col");
        assert_eq!(sanitize("Région"), "region");
    }

    #[test]
    fn dedupe_does_not_create_a_new_collision() {
        let mut n = vec!["a".to_string(), "a".to_string(), "a_2".to_string()];
        dedupe(&mut n);
        assert_eq!(n, vec!["a", "a_2", "a_2_2"]);
    }

    #[test]
    fn footer_detection_wants_an_exact_label() {
        // An empty `sampled` slice never corroborates a repeat, so these
        // exercise only the label-matching half of the rule.
        let none: Vec<Vec<String>> = Vec::new();
        assert_eq!(footer_rows(Some("Total;1;2"), Some(';'), &none), 1);
        assert_eq!(footer_rows(Some("Zwischensumme,1"), Some(','), &none), 1);
        // The label is not always first.
        assert_eq!(footer_rows(Some("2025-12-31,Total,,14337.00"), Some(','), &none), 1);
        assert_eq!(footer_rows(Some("Summe:,1"), Some(','), &none), 1);
        // ...but a company whose name merely starts with one is a data row,
        // and dropping it would be silent data loss.
        assert_eq!(footer_rows(Some("2025-12-31,Total Quality AG,1"), Some(','), &none), 0);
        assert_eq!(footer_rows(Some("Totally Fine Ltd,1"), Some(','), &none), 0);
        assert_eq!(footer_rows(Some("Summe Ost GmbH,1"), Some(','), &none), 0);
        assert_eq!(footer_rows(Some("Ost,1"), Some(','), &none), 0);
        assert_eq!(footer_rows(None, Some(','), &none), 0);
        // No delimiter: the line is tested as a prefix.
        assert_eq!(footer_rows(Some("GESAMT   1 574 559.68"), None, &none), 1);
    }

    #[test]
    fn a_repeated_label_is_a_category_not_a_footer() {
        let rows: Vec<Vec<String>> = (0..10)
            .map(|i| vec![format!("S{i}"), "total".into(), "1".into()])
            .collect();
        assert_eq!(footer_rows(Some("S9,total,1"), Some(','), &rows), 0);
        let once: Vec<Vec<String>> = vec![vec!["S1".into(), "retail".into(), "1".into()]];
        assert_eq!(footer_rows(Some("Total,,14337.00"), Some(','), &once), 1);
    }
}
