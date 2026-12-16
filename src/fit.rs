//! Planning a spec *onto* a declared target.
//!
//! This is the inversion the whole design turns on. [`crate::sniff`] runs
//! forward — it reads a file and emits whatever columns it finds. `fit` runs
//! backward: it is handed the columns you *want* and has to find, for each
//! one, a column of this file that produces it, or say why it cannot.
//!
//! ```text
//!   sniff:  file ──► whatever columns fall out
//!   fit:    target + file ──► a spec proved to land on the target, or a gap
//! ```
//!
//! # How it works
//!
//! 1. **Frame.** Ask the sniffer for the file's shape — delimiter, encoding,
//!    sheet, title rows, header rows. That part of its answer is about the
//!    file and is reused wholesale; only its *columns* are thrown away.
//! 2. **Bind.** For each declared column, find the post-transform header cell
//!    that supplies it. Zero candidates is a gap. **Two is also a gap** — a
//!    binder that takes the first of two columns named `Betrag` is right half
//!    the time and silent about which half.
//! 3. **Type by checking, not by preferring.** The type is already declared,
//!    so there is nothing to infer: the question is only whether this column's
//!    values *can* produce it. Candidates are checked with
//!    [`crate::engine::build_column_at`] — the same function the executor
//!    uses — so a candidate that type-checks here cannot fail differently
//!    there.
//! 4. **Gate.** `validate` + [`crate::conform::conforms`] + a dry run.
//!
//! # What it refuses, and why that is the feature
//!
//! Two date formats that both parse every value are not a tie to be broken by
//! preference. `03.04.2025` is either March or April, the file does not say,
//! and a `Date32` column with the wrong month is exactly the plausible wrong
//! number the project exists to refuse. So ambiguity is a gap — unless the
//! target's `date_order` settles it, which is a human saying which convention
//! their exports use.
//!
//! The ambiguity test is exact rather than heuristic: two formats are
//! ambiguous only if they **disagree on a value actually in this file**. Both
//! are applied to the probe and the resulting arrays compared, so `%d.%m.%Y`
//! and `%m.%d.%Y` are a gap on a file containing `03.04.2025` and are not a
//! gap on one whose every day-of-month exceeds twelve.

use std::path::Path;

use anyhow::{Context, Result};
use datafusion::arrow::array::ArrayRef;
use datafusion::arrow::datatypes::DataType as ArrowType;

use crate::config::Limits;
use crate::conform::{conforms, Mismatch};
use crate::engine::{self, ExtractOpts};
use crate::numfmt;
use crate::sniff;
use crate::spec::{Rounding, ColumnSpec, DType, EpochUnit, Extraction, InferenceMethod, ParseSpec, Transform, ValueParsing};
use crate::target::Wide;
use crate::target::{DateOrder, MatchMode, Target, Verify};

/// A declared column this file cannot supply, and why.
///
/// Every variant carries what to *do* about it. A gap the user cannot act on
/// is just a refusal.
#[derive(Debug, Clone)]
pub enum Gap {
    /// Nothing in the file's header binds.
    NoCandidate {
        column: String,
        want: String,
        /// Every name that was looked for, so the user can see what to add.
        tried: Vec<String>,
        header: Vec<String>,
        /// A column of the file whose *values* include this column's name.
        ///
        /// When a target asks for `q1` and the file has a `quarter` column
        /// holding `Q1`, the file is not missing the data — it is in long
        /// form, and the name is one row's worth of it. tdy has no pivot, so
        /// this cannot be planned; saying which column holds the names is the
        /// difference between "no column binds" and an answer.
        long_form: Option<Box<str>>,
        /// Header cells of this file that read as this column's type, when
        /// there are two or more and the target declares no wide reading:
        /// the file may hold one column per value of this column. Empty
        /// otherwise. A hint naming the declaration, never a plan. Boxed:
        /// it is rare, and every fallible step of the planner returns a
        /// `Gap`.
        wide: Option<Box<Vec<String>>>,
    },
    /// The target declares a wide reading (`from = 'header'` / `'cells'`)
    /// and this member, which has neither column by name, cannot be read
    /// through it.
    Wide { column: String, why: String },
    /// The target declares a column as the file's section labels
    /// (`from = 'section_labels'`) and this member, which has no column by
    /// that name, cannot be read that way.
    Sections { column: String, why: String },
    /// More than one header cell binds, and tdy will not choose.
    Ambiguous {
        column: String,
        /// (0-based position, the file's own spelling)
        candidates: Vec<(usize, String)>,
    },
    /// A column binds, but its values cannot produce the declared type.
    Untypable {
        column: String,
        source: String,
        want: String,
        why: String,
    },
    /// A separator character could be a decimal point or a thousands
    /// separator, and nothing in the column settles it.
    AmbiguousSeparator {
        column: String,
        source: String,
        separator: char,
        example: String,
    },
    /// Several formats parse every value and disagree about what they mean.
    AmbiguousFormat {
        column: String,
        source: String,
        formats: Vec<String>,
        example: String,
    },
    /// A NOT NULL column whose declared `pointer` finds nothing (or a null)
    /// in the value it binds, at a row of this file.
    NothingAtPointer { column: String, source: String, pointer: String, want: String, row: usize },
    /// Two declared columns both bind the same column of the file.
    ///
    /// tdy has no computed columns, so the two would be byte-identical: a
    /// target that asks for `net` and `gross` and gets the same numbers twice
    /// is a target with a typo in it, not a dataset.
    Collides { column: String, other: String, source: String },
}

impl Gap {
    pub fn column(&self) -> &str {
        match self {
            Gap::NoCandidate { column, .. }
            | Gap::Wide { column, .. }
            | Gap::Sections { column, .. }
            | Gap::Ambiguous { column, .. }
            | Gap::Untypable { column, .. }
            | Gap::AmbiguousSeparator { column, .. }
            | Gap::AmbiguousFormat { column, .. }
            | Gap::Collides { column, .. }
            | Gap::NothingAtPointer { column, .. } => column,
        }
    }

    /// What a user reads, ending in the edit that fixes it.
    pub fn message(&self) -> String {
        match self {
            Gap::Wide { column, why } => format!(
                "`{column}`: the target declares a wide reading (from = 'header' / 'cells'), \
                 and this file has no column by that name\n    {why}"
            ),
            Gap::Sections { column, why } => format!(
                "`{column}`: the target declares from = 'section_labels', and this file has \
                 no column by that name\n    {why}"
            ),
            Gap::NoCandidate { column, want, tried, header, long_form, wide } => {
                let shown: Vec<String> =
                    header.iter().take(12).map(|h| format!("{h:?}")).collect();
                let more = header.len().saturating_sub(shown.len());
                // A name that appears among a column's *values* is not a
                // missing column, it is a reshaping problem, and telling
                // someone to add `matches` for it sends them looking for
                // something that is not there.
                let remedy = match long_form {
                    Some(holder) => format!(
                        "but {holder:?} holds {column:?} as a value, so this file is in long \
                         form and the declared columns are its rows.\n    \
                         tdy has no pivot: reshape it before tdy sees it, or declare the \
                         long shape instead (one row per {holder}, with a value column)."
                    ),
                    None if wide.is_some() => format!(
                        "but {} header cell(s) read as {want}: {}\n    \
                         If this file is laid out wide — one column per `{column}` — declare \
                         the reading:\n      \
                         {column} {want} OPTIONS(from = 'header')\n      \
                         and OPTIONS(from = 'cells') on the column the cells under them hold.\n    \
                         If one of the file's columns supplies it instead, say so with \
                         OPTIONS(matches = '…').",
                        wide.as_ref().map_or(0, |w| w.len()),
                        quoted(wide.as_deref().map_or(&[][..], |w| w.as_slice()), 8),
                    ),
                    None => format!(
                        "If one of those supplies it, say so:\n      \
                         {column} {want} OPTIONS(matches = '…')\n    \
                         If none does, this file cannot join the dataset."
                    ),
                };
                format!(
                    "`{column}` ({want}): no column of this file binds\n    \
                     looked for {}\n    \
                     the file has [{}{}]\n    \
                     {remedy}",
                    tried.iter().map(|t| format!("{t:?}")).collect::<Vec<_>>().join(", "),
                    shown.join(", "),
                    if more > 0 { format!(", … {more} more") } else { String::new() }
                )
            }
            Gap::Ambiguous { column, candidates } => format!(
                "`{column}`: {} columns of this file match, which is ambiguous\n    \
                 {}\n    \
                 tdy will not choose between them — they may well mean different things.",
                candidates.len(),
                candidates
                    .iter()
                    .map(|(i, n)| format!("column {} named {n:?}", i + 1))
                    .collect::<Vec<_>>()
                    .join(" and ")
            ),
            Gap::Untypable { column, source, want, why } => format!(
                "`{column}` ({want}): reads {source:?}, whose values cannot produce that type\n    \
                 {why}"
            ),
            Gap::AmbiguousSeparator { column, source, separator, example } => format!(
                "`{column}`: in {source:?}, {separator:?} could be a decimal point or a \
                 thousands separator, and nothing in the column settles it\n    \
                 {example} means two numbers a thousand apart\n    \
                 Declare which convention these exports use: \
                 WITH (decimal_separator = '{}').",
                if *separator == ',' { '.' } else { ',' }
            ),
            Gap::AmbiguousFormat { column, source, formats, example } => {
                // Name the orders actually in conflict: `dmy` is no help
                // against a day-first/year-first conflict, nor once `mdy` is
                // already declared.
                let mut orders: Vec<&str> = Vec::new();
                for o in formats.iter().filter_map(|f| field_order(f)) {
                    let name = match o {
                        DateOrder::Dmy => "dmy",
                        DateOrder::Mdy => "mdy",
                        DateOrder::Ymd => "ymd",
                    };
                    if !orders.contains(&name) {
                        orders.push(name);
                    }
                }
                let remedy = if orders.len() >= 2 {
                    format!(
                        "Declare which of these orders the exports use: {}.",
                        orders
                            .iter()
                            .map(|o| format!("WITH (date_order = '{o}')"))
                            .collect::<Vec<_>>()
                            .join(" or ")
                    )
                } else {
                    "Pin the format in the member's sidecar: these formats share a \
                     day/month/year order, so no date_order separates them."
                        .to_string()
                };
                format!(
                    "`{column}`: {source:?} parses under more than one format, and they disagree\n    \
                     {}\n    \
                     {example}\n    \
                     {remedy}",
                    formats.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>().join(" and ")
                )
            }
            Gap::NothingAtPointer { column, source, pointer, want, row } => format!(
                "`{column}` ({want}): pointer {pointer:?} finds nothing (or a null) in {source:?} at \
                 row {row}, and the column is NOT NULL\n    \
                 declare it nullable if this member may lack it"
            ),
            Gap::Collides { column, other, source } => format!(
                "`{column}` and `{other}` both bind {source:?} — the same column of the file, \
                 twice\n    tdy has no computed columns, so both would hold identical \
                 values.\n    fix: give one of them its own `OPTIONS (matches = '<other \
                 header>')`, or drop it from the target"
            ),
        }
    }
}

/// A spec proved to land on the target, plus anything worth saying about it.
#[derive(Debug, Clone)]
pub struct Fitted {
    pub spec: ParseSpec,
    /// Per-column notes: what was bound to what, and anything a reviewer
    /// should look at. Recorded so the mapping is auditable after the fact.
    pub notes: Vec<String>,
    /// Why this plan needs a human before it runs, if it does. See
    /// [`review_reasons`].
    pub review: Option<String>,
}

/// What in a spec rests on a judgement rather than a proof.
///
/// The line this draws is the sharpest one in the design. Everything the
/// planner does is mechanically checked — the binding was unambiguous, the
/// schema conforms, the values parse — and none of that can establish that a
/// column of integers is *francs* rather than *Rappen*. A `decimal_shift` is
/// exact, lossless and self-evidencing, and it is still somebody's claim
/// about what a file means. So it is accepted by a person, once, recorded
/// against that file's bytes and that declaration.
pub fn review_reasons(spec: &ParseSpec) -> Vec<String> {
    let mut out = Vec::new();
    for t in &spec.transforms {
        if let Transform::Constant { name, value } = t {
            if value.is_empty() {
                // A null fill states only that the file lacks the column,
                // which conformance already proved by failing to bind it; the
                // planner emits it under the target's own `if_missing =
                // 'null'`, and a hand-written one asserts nothing a query
                // could mistake for data.
                continue;
            }
            out.push(format!(
                "`{name}` is filled with the constant {value:?} in every row — data the \
                 file does not contain, asserted by whoever wrote the spec"
            ));
        }
    }
    // A legacy multi-byte encoding is never stated by the file: it is a
    // statistical guess or a person's claim, and under a wrong one bytes that
    // were ASCII become half of another character.
    if let Extraction::Delimited { encoding: Some(e), .. }
    | Extraction::FixedWidth { encoding: Some(e), .. }
    | Extraction::Lines { encoding: Some(e), .. } = &spec.extraction
    {
        if sniff::is_multibyte_guess(e) {
            out.push(multibyte_reason(e));
        }
    }
    for t in &spec.transforms {
        if let Some(r) = unpivot_reason_of(t) {
            out.push(r);
        }
        if let Transform::SectionLabels { column, into, .. } = t {
            out.push(sections_reason(column, into));
        }
    }
    for c in &spec.columns {
        // A two-digit year lands in a century the file never states — the
        // window decides it, and whether 45 is 1945 or 2045 is a fact about
        // the world, declared (`year_pivot`) or left at chrono's default.
        if let Some((from, to)) = crate::spec::two_digit_year_window(c) {
            let why = match c.parse.year_pivot {
                Some(p) => format!("year_pivot {p}"),
                None => "chrono's default; set `year_pivot` to change".to_string(),
            };
            out.push(format!(
                "`{}` reads two-digit years as {from}–{to} ({why}), a century no value in \
                 the file states",
                c.name
            ));
        }
        // An epoch says a column of integers is time at all — `45000` is a
        // count or 2023-03-15 — and no value in the file states which.
        if let Some(unit) = crate::spec::effective_epoch(c) {
            out.push(epoch_reason(&c.name, unit));
        }
        if let Some(shift) = c.parse.decimal_shift {
            if shift != 0 {
                out.push(format!(
                    "`{}` applies decimal_shift = {shift}, which changes every value in the \
                     column (a factor of {})",
                    c.name,
                    if shift < 0 { "10^-".to_string() + &(-shift).to_string() } else {
                        "10^".to_string() + &shift.to_string()
                    }
                ));
            }
        }
    }
    out
}

/// Why a `section_labels` step waits on a person: a row holding one cell is
/// a label or a record whose values are missing, and the file marks neither.
/// A declared `pattern` says which rows are labels, and then nobody is asked.
fn sections_reason(column: &str, into: &str) -> String {
    format!(
        "`{into}` is read from the rows that hold only `{column}`, taken as labels of the \
         rows under them and removed — nothing in the file marks such a row as a label \
         rather than a record whose values are missing. Accept only if each label is a \
         heading; a `pattern` only the labels match settles it without asking"
    )
}

/// Why an unpivot waits on a person: the value column's name is nowhere in
/// the file. The cells are numbers under headers; that they are *revenue* is
/// said by the spec alone — or by the target, which then authorises it.
fn unpivot_reason(n: usize, variable: &str, value: &str) -> String {
    format!(
        "`{value}` is read from the cells under {n} column(s) unpivoted into `{variable}` — \
         no column of the file is named `{value}`, so what those cells are is asserted by \
         whoever wrote the spec"
    )
}

/// [`unpivot_reason`] for a transform, `None` when it is no unpivot. The
/// columns an unpivot with `levels` reads from the header are those levels.
fn unpivot_reason_of(t: &Transform) -> Option<String> {
    let Transform::Unpivot { value_columns, variable_name, value_name, levels, .. } = t else {
        return None;
    };
    let into = if levels.is_empty() {
        variable_name.clone()
    } else {
        levels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join("`, `")
    };
    Some(unpivot_reason(value_columns.len(), &into, value_name))
}

/// Is `t` an unpivot of `spec` into the columns `wide` declares: its value
/// column feeding the `from = 'cells'` column, and its key — the header
/// cell, or one header row per declared `row` — the `from = 'header'` ones?
fn unpivot_declared(spec: &ParseSpec, t: &Transform, wide: &crate::target::WideDecl<'_>) -> bool {
    let Transform::Unpivot { variable_name, value_name, levels, .. } = t else { return false };
    let col = |n: &str, tc: &crate::target::TargetColumn| {
        spec.columns.iter().any(|c| c.name == tc.name && c.source_name() == n)
    };
    if !col(value_name, wide.value) {
        return false;
    }
    if wide.by_row() {
        levels.len() == wide.keys.len()
            && wide.keys.iter().all(|k| {
                levels.iter().any(|l| Some(l.row) == k.header_row && col(&l.name, k))
            })
    } else {
        levels.is_empty() && col(variable_name, wide.key())
    }
}

fn epoch_reason(column: &str, unit: EpochUnit) -> String {
    let name = serde_json::to_value(unit)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    format!("`{column}` reads integers as time (epoch = {name}), which no value in the file states")
}

/// [`review_reasons`], less what the target's own declarations authorise.
///
/// A `%y` column read with exactly the century window its target column
/// declares (`year_pivot`) asks a person nothing the reviewed declaration has
/// not already answered — the same footing as `round` and `if_missing =
/// 'null'`. A spec reading `%y` under a target that declares no window, or a
/// different one, keeps its reason: the declaration authorises its own
/// reading, not whatever a hand-written sidecar says.
fn multibyte_reason(e: &str) -> String {
    format!(
        "the text is read as {e}, an encoding nothing in the file states, under which \
         bytes that are ASCII can be read as part of another character — accept only \
         if the file is in that encoding (otherwise set `encoding` in its sidecar, or \
         declare it for the pile: WITH (encoding = '…'))"
    )
}

/// The text encoding `spec` reads, when the target declares that very one:
/// the declaration in the reviewed `.tdy.sql` is the person's claim, and
/// `text_reading` checked the file's bytes against it.
fn declared_encoding_of<'a>(spec: &'a ParseSpec, target: &Target) -> Option<&'a str> {
    let (Extraction::Delimited { encoding: Some(e), .. }
    | Extraction::FixedWidth { encoding: Some(e), .. }
    | Extraction::Lines { encoding: Some(e), .. }) = &spec.extraction
    else {
        return None;
    };
    let label = |l: &str| encoding_rs::Encoding::for_label(l.as_bytes());
    (label(e).is_some() && label(e) == target.encoding.as_deref().and_then(label)).then_some(e.as_str())
}

/// What kind of file `path` is read as under `target`: a workbook by its
/// name, as ever; anything else as the target's `format` declares, and by
/// its name where the target declares none.
pub(crate) fn file_format(path: &Path, target: &Target) -> crate::sample::FormatGuess {
    use crate::sample::FormatGuess;
    use crate::target::FileFormat;
    match (crate::sample::guess_format(path), target.format) {
        (FormatGuess::Excel, _) => FormatGuess::Excel,
        (_, Some(FileFormat::Json)) => FormatGuess::Json,
        (_, Some(FileFormat::Delimited)) => FormatGuess::Delimited,
        (guess, None) => guess,
    }
}

/// What a target's `encoding` says about one file, from the file's bytes.
///
/// `None` when the target declares none or the file is not text, which the
/// option does not speak about. The declaration replaces the *guess*, not a
/// fact: a file that is valid UTF-8 with non-ASCII bytes, or UTF-16, states
/// its encoding and is read as that, with a note. Anything else is read as
/// declared — and refused when its bytes are not text in that encoding,
/// where the executor would put U+FFFD and go on.
pub(crate) fn text_reading(
    path: &Path,
    target: &Target,
    limits: Limits,
) -> Result<Option<sniff::DeclaredEncoding>, FitError> {
    use crate::sample::FormatGuess;
    use crate::stream::ByteCensus;
    let Some(label) = target.encoding.as_deref() else { return Ok(None) };
    if !matches!(file_format(path, target), FormatGuess::Delimited | FormatGuess::Unknown) {
        return Ok(None);
    }
    let declared = encoding_rs::Encoding::for_label(label.as_bytes())
        .expect("Target::parse stores only labels encoding_rs knows");
    let census = crate::stream::byte_census(path, limits)
        .with_context(|| format!("reading {}", path.display()))
        .map_err(FitError::Unreadable)?;
    let as_declared = sniff::DeclaredEncoding { declared, read_as: Some(declared), non_ascii: 0 };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let clean = |d: sniff::DeclaredEncoding| match crate::stream::first_malformed(path, declared, limits) {
        Ok(None) => Ok(Some(d)),
        Ok(Some(at)) => Err(FitError::Declared(format!(
            "the target declares encoding = '{label}', and {name} holds bytes that are not \
             text in it (near byte {at}). Read anyway they would become U+FFFD. If the \
             file is in another encoding, exclude it or change the declaration; if it is \
             damaged, a hand-written sidecar (method = \"manual\", encoding = \"{label}\") \
             reads it as it is"
        ))),
        Err(e) => Err(FitError::Unreadable(e)),
    };
    match census {
        ByteCensus::Utf16 => Ok(Some(sniff::DeclaredEncoding { read_as: None, ..as_declared })),
        // The same text under every ASCII-compatible encoding; ISO-2022-JP
        // is the one whose escape sequences are ASCII bytes.
        ByteCensus::Ascii if declared != encoding_rs::ISO_2022_JP => Ok(Some(as_declared)),
        ByteCensus::Ascii => clean(as_declared),
        ByteCensus::Utf8 { .. } if declared == encoding_rs::UTF_8 => Ok(Some(as_declared)),
        ByteCensus::Utf8 { non_ascii } => Ok(Some(sniff::DeclaredEncoding {
            read_as: Some(encoding_rs::UTF_8),
            non_ascii,
            ..as_declared
        })),
        ByteCensus::NotUtf8 { at, .. } if declared == encoding_rs::UTF_8 => Err(FitError::Declared(format!(
            "the target declares encoding = 'utf-8', and {name} is not valid UTF-8 (first \
             at byte {at}). Read anyway those bytes would become U+FFFD. If the file is in \
             another encoding, exclude it or change the declaration; if it is damaged, a \
             hand-written sidecar (method = \"manual\", encoding = \"utf-8\") reads it as it is"
        ))),
        // The executor's decoder obeys a byte order mark over any label.
        ByteCensus::NotUtf8 { at, bom: true } => Err(FitError::Declared(format!(
            "{name} begins with a UTF-8 byte order mark and is not valid UTF-8 (first at \
             byte {at}); the target declares encoding = '{label}', and tdy will not choose \
             between the mark and the declaration. A hand-written sidecar settles it"
        ))),
        ByteCensus::NotUtf8 { .. } => clean(as_declared),
    }
}

pub fn review_reasons_for(spec: &ParseSpec, target: &Target) -> Vec<String> {
    review_reasons_of(spec, target, false)
}

/// [`review_reasons_for`], told whether a person wrote the spec.
///
/// It matters for one reading. Which header cells an unpivot takes is held
/// to the declaration by conformance when the key is the header cell
/// itself; when the keys are rows of a header in several rows
/// (`row = 'k'`), a column's name no longer shows its cells, and only a
/// plan — which reads the file — checks them. tdy's own such plans are made
/// again at every fit; a hand-written one keeps its review.
pub fn review_reasons_of(spec: &ParseSpec, target: &Target, manual: bool) -> Vec<String> {
    let declared = |c: &ColumnSpec| target.columns.iter().find(|tc| tc.name == c.name);
    // An epoch the target column declares, unit for unit, is authorised the
    // same way: its reason is exactly the one `review_reasons` would give.
    let epochs: Vec<String> = spec
        .columns
        .iter()
        .filter_map(|c| {
            let unit = crate::spec::effective_epoch(c)?;
            (declared(c)?.epoch == Some(unit)).then(|| epoch_reason(&c.name, unit))
        })
        .collect();
    let authorised: Vec<String> = spec
        .columns
        .iter()
        .filter(|c| crate::spec::two_digit_year_window(c).is_some())
        .filter(|c| {
            target.columns.iter().any(|tc| {
                tc.name == c.name && tc.year_pivot.is_some() && tc.year_pivot == c.parse.year_pivot
            })
        })
        .map(|c| format!("`{}` reads two-digit years as ", c.name))
        .collect();
    // An unpivot into exactly the two columns the target declares wide
    // (`from = 'header'` / `'cells'`) is the reading the declaration states.
    let wide = target.wide();
    let unpivots: Vec<String> = spec
        .transforms
        .iter()
        .filter_map(|t| {
            let w = wide.as_ref()?;
            (unpivot_declared(spec, t, w) && !(manual && w.by_row()))
                .then(|| unpivot_reason_of(t))
                .flatten()
        })
        .collect();
    // Section labels read into the column the target declares them for,
    // under the pattern it declares. Only a pattern says which rows are
    // labels: declared without one, the reading is authorised and which rows
    // it took in this file is still a person's to look at.
    let sections: Vec<String> = spec
        .transforms
        .iter()
        .filter_map(|t| {
            let Transform::SectionLabels { column, into, pattern } = t else { return None };
            let tc = target.sections()?;
            let made = spec.columns.iter().any(|c| c.name == tc.name && c.source_name() == into);
            let pinned = tc.sections.as_ref().is_some_and(|d| d.pattern.is_some() && d.pattern == *pattern);
            (made && pinned).then(|| sections_reason(column, into))
        })
        .collect();
    review_reasons(spec)
        .into_iter()
        .filter(|r| !sections.contains(r))
        .filter(|r| !authorised.iter().any(|a| r.starts_with(a.as_str())))
        .filter(|r| !epochs.contains(r))
        .filter(|r| !unpivots.contains(r))
        .filter(|r| declared_encoding_of(spec, target).is_none_or(|e| *r != multibyte_reason(e)))
        .collect()
}

/// Why a fit failed. Gaps are the interesting case; the rest are errors about
/// the file or the plan rather than about the mapping.
#[derive(Debug)]
pub enum FitError {
    /// The file could not be read or framed at all.
    Unreadable(anyhow::Error),
    /// One or more declared columns could not be supplied.
    Gaps(Vec<Gap>),
    /// A plan was built and then failed its own gate. A bug if it happens:
    /// the binder should not be able to produce a non-conforming plan.
    Rejected(Vec<Mismatch>),
    /// The plan conformed but could not parse the file.
    DryRun(anyhow::Error),
    /// More than one of the file's frames — record arrays, sheets — produces
    /// the declared table, and tdy will not choose between two complete,
    /// well-typed, different answers.
    AmbiguousFrame { what: String, field: String, choices: Vec<String> },
    /// The file contradicts something the target declares about every member
    /// (its `encoding`), which no frame and no model can cure.
    Declared(String),
}

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FitError::Unreadable(e) => write!(f, "{e:#}"),
            FitError::Gaps(g) => {
                for gap in g {
                    writeln!(f, "  {}", gap.message())?;
                }
                Ok(())
            }
            FitError::AmbiguousFrame { what, field, choices } => {
                writeln!(
                    f,
                    "  {} {what} in this file ALL produce the declared table:",
                    choices.len()
                )?;
                for c in choices {
                    writeln!(f, "    {}", frame_setting(field, c))?;
                }
                let settings = if field == JSON_FRAME_FIELDS {
                    "record = true, or pointer = \"...\"".to_string()
                } else {
                    format!("{field} = \"...\"")
                };
                writeln!(
                    f,
                    "  Each is a complete, well-typed, different answer, and choosing one \
                     would be a guess.\n  \
                     fix: write the {field} you mean into the sidecar ([spec.extraction] \
                     {settings}) and mark it method = \"manual\""
                )?;
                if field == "sheet_name" {
                    writeln!(f, "  or declare it for every workbook of the dataset, in the target: WITH (…, sheet = '<name>')")?;
                }
                Ok(())
            }
            FitError::Rejected(m) => {
                writeln!(f, "  internal: the fitted plan does not conform to its own target")?;
                for x in m {
                    writeln!(f, "  {}", x.message())?;
                }
                Ok(())
            }
            FitError::DryRun(e) => write!(f, "  the plan conforms but does not parse: {e:#}"),
            FitError::Declared(why) => write!(f, "  {why}"),
        }
    }
}

/// A source column that *could* supply a declared column, offered for a human
/// to accept or reject.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub column: String,
    pub want: String,
    /// (the file's spelling, why it is a candidate)
    pub candidates: Vec<(String, String)>,
}

impl Proposal {
    /// Pasteable SQL, because the remedy should be copyable rather than
    /// described.
    ///
    /// `existing` is the column's already-declared match list; the column's
    /// own name is not included, since the binder always tries that first.
    pub fn message(&self, existing: &[String]) -> String {
        let mut names: Vec<String> = existing.iter().filter(|n| **n != self.column).cloned().collect();
        for (src, _) in &self.candidates {
            if !names.contains(src) {
                names.push(src.clone());
            }
        }
        let mut out = String::from("could be supplied by:");
        for (src, why) in &self.candidates {
            out.push_str(&format!("\n  {src:?}  — {why}"));
        }
        out.push_str(&format!(
            "\nType-compatible is not the same as correct — a discount column parses as \
             money too.\nIf one of them is right, say so:\n  {} {} OPTIONS(matches = '{}')",
            self.column,
            self.want,
            crate::target::list_literal(&names)
        ));
        out
    }
}

/// For each declared column nothing bound, which of the file's *unbound*
/// columns could produce its type.
///
/// Mechanical and deliberately modest. It says a column's values parse as the
/// declared type — never that it means the right thing. A `Rabatt` column
/// parses as `DECIMAL(14,2)` exactly as well as a `Betrag` does, and choosing
/// between them is the judgement this tool does not make.
pub fn propose(path: &Path, target: &Target, limits: Limits) -> Result<Vec<Proposal>, FitError> {
    let one = match declared_ranges(path, target, limits) {
        Some(DeclaredRanges::Read(rs)) => rs.into_iter().next(),
        _ => None,
    };
    propose_in(path, one.as_ref(), target, limits)
}

/// [`propose`] over one declared range of a workbook, or the whole file.
pub fn propose_in(
    path: &Path,
    range: Option<&DeclaredRange>,
    target: &Target,
    limits: Limits,
) -> Result<Vec<Proposal>, FitError> {
    let draft = match range {
        Some(r) => range_frame(path, r, target, limits)?,
        None => sniff_draft(path, target, limits)?,
    };
    let Probe { header, origin, rows, .. } =
        probe(path, &draft, limits).map_err(FitError::Unreadable)?;

    // Anything already spoken for is not a candidate for something else.
    let taken: Vec<usize> = target
        .columns
        .iter()
        .filter_map(|tc| {
            let c = bind(tc, &origin, target.match_mode);
            (c.len() == 1).then(|| c[0].0)
        })
        .collect();

    // A long-form column has nothing to propose: its data is spread over the
    // rows, and the one column whose values happen to type-check (`umsatz`
    // for `q1`) is the binding that would put every quarter into one.
    let unbound: Vec<&crate::target::TargetColumn> = target
        .columns
        .iter()
        .filter(|tc| tc.source.is_none() && bind(tc, &origin, target.match_mode).is_empty())
        .collect();
    let long_form = long_form_holders(&unbound, &origin, &rows, target.match_mode);

    let mut out = Vec::new();
    for tc in &target.columns {
        if tc.source.is_some() || !bind(tc, &origin, target.match_mode).is_empty() || long_form.contains_key(&tc.name) {
            continue;
        }
        let mut candidates = Vec::new();
        for (i, name) in origin.iter().enumerate() {
            if taken.contains(&i) {
                continue;
            }
            let raw: Vec<&str> =
                rows.iter().map(|r| r.get(i).map(|s| s.as_str()).unwrap_or("")).collect();
            // A declared pointer is part of what the column asks of a
            // candidate: the pointed-at values are what must type-check.
            let Ok(pointed) = pointed_values(tc, &draft.extraction, &raw) else { continue };
            let values: Vec<&str> = match &pointed {
                Some(p) => p.iter().map(String::as_str).collect(),
                None => raw,
            };
            let addressable = header.get(i).cloned().unwrap_or_else(|| name.clone());
            if type_for(
                &Want { column: &tc.name, source: &addressable, dtype: &tc.dtype, nullable: tc.nullable, round: tc.round, year_pivot: tc.year_pivot, epoch: tc.epoch, na: &tc.na_values, keep_ws: tc.keep_whitespace, formats: &tc.formats },
                &values,
                target.date_order,
                target.decimal_separator,
            )
            .is_ok()
            {
                let n = values.iter().filter(|v| !sniff::is_na(v)).count();
                candidates.push((
                    name.clone(),
                    format!("all {n} sampled value(s) parse as {}", render(&tc.dtype)),
                ));
            }
        }
        if !candidates.is_empty() {
            out.push(Proposal {
                column: tc.name.clone(),
                want: render(&tc.dtype),
                candidates,
            });
        }
    }
    Ok(out)
}

/// Plan a spec for `path` that lands on `target`.
pub fn fit(path: &Path, target: &Target, limits: Limits) -> Result<Fitted, FitError> {
    match declared_ranges(path, target, limits) {
        Some(DeclaredRanges::Read(ranges)) => {
            let [one] = ranges.as_slice() else {
                return Err(FitError::Declared(format!(
                    "the target declares {} ranges, each a table and a member of its own, and \
                     fitting one file reads one table. Fit the pile instead: `tdy fit TARGET` \
                     with no file makes {} the members `{}#1` to `{}#{}`",
                    ranges.len(),
                    if ranges.len() == 2 { "both" } else { "them" },
                    short_name(path),
                    short_name(path),
                    ranges.len()
                )));
            };
            let around = range_surroundings(path, one, &ranges, limits)?;
            let mut f = fit_range(path, one, target, limits)?;
            f.spec.notes.extend(around.notes);
            f.review = match (f.review.take(), around.review) {
                (Some(a), Some(b)) => Some(format!("{a}; {b}")),
                (a, b) => a.or(b),
            };
            return Ok(f);
        }
        Some(DeclaredRanges::Refused(e)) => return Err(e),
        None => {}
    }
    let mut fitted = match declared_sheet(path, target, limits) {
        Some(DeclaredSheet::Read(s)) => {
            let mut f = fit_sheet(path, &s, target, limits)?;
            f.spec.notes.push(format!("sheet {s:?} is read, as the target declares (sheet = '{s}')"));
            f
        }
        Some(DeclaredSheet::Absent(e)) => return Err(e),
        None => fit_frames(path, target, limits)?,
    };
    if let Some(reason) = empty_array_reason(&fitted.spec, path, limits) {
        fitted.review = Some(match fitted.review.take() {
            Some(prev) => format!("{prev}; {reason}"),
            None => reason,
        });
    }
    Ok(fitted)
}

/// What a target's `sheet` option says about one file.
pub enum DeclaredSheet {
    /// The workbook has the sheet: it is the one read.
    Read(String),
    /// The workbook has no sheet by that name; the refusal names those it has.
    Absent(FitError),
}

/// The declared sheet as it applies to `path`: `None` when the target
/// declares none or the file is not a workbook, which the option does not
/// speak about. No elimination runs under a declaration — the other sheets
/// are not candidates, whatever they would produce.
pub fn declared_sheet(path: &Path, target: &Target, limits: Limits) -> Option<DeclaredSheet> {
    let want = target.sheet.as_ref()?;
    let shapes = crate::engine::excel_sheet_shapes(path, limits).ok()?;
    Some(if shapes.iter().any(|sh| sh.name == *want) {
        DeclaredSheet::Read(want.clone())
    } else {
        DeclaredSheet::Absent(FitError::Unreadable(anyhow::anyhow!(
            "the target declares sheet = '{want}', and {} has no sheet by that name. Its sheets: {}. \
             A sheet name is matched as written; exclude the file, or change the declaration",
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            shapes.iter().map(|sh| format!("{:?}", sh.name)).collect::<Vec<_>>().join(", ")
        )))
    })
}

/// One table a target's `ranges` names in one workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredRange {
    pub sheet: String,
    /// In the one spelling [`crate::spec::a1_text`] gives.
    pub a1: String,
    /// Its 1-based place in the declared list: the member's `#N`.
    pub ordinal: u32,
}

/// What a target's `ranges` option says about one file.
pub enum DeclaredRanges {
    Read(Vec<DeclaredRange>),
    /// The workbook cannot hold them: no such sheet, or several and the
    /// target does not say which.
    Refused(FitError),
}

/// What the note on a member read from a declared range begins with.
pub const RANGE_READ: &str = "declared range ";
/// What the note about filled cells touching a declared range begins with.
pub const RANGE_EDGE: &str = "beside declared range ";
/// What the note about the rest of the sheet begins with.
pub const RANGE_OUTSIDE: &str = "outside the declared ranges, ";

/// The declared ranges as they apply to `path`: `None` when the target
/// declares none or the file is not a workbook, which the option does not
/// speak about (as `sheet` does not).
pub fn declared_ranges(path: &Path, target: &Target, limits: Limits) -> Option<DeclaredRanges> {
    if target.ranges.is_empty() || file_format(path, target) != crate::sample::FormatGuess::Excel {
        return None;
    }
    let sheet = match declared_sheet(path, target, limits) {
        Some(DeclaredSheet::Read(s)) => s,
        Some(DeclaredSheet::Absent(e)) => return Some(DeclaredRanges::Refused(e)),
        None => {
            let shapes = crate::engine::excel_sheet_shapes(path, limits).ok()?;
            match shapes.as_slice() {
                [one] => one.name.clone(),
                several => {
                    return Some(DeclaredRanges::Refused(FitError::Declared(format!(
                        "the target declares ranges, and {} has {} sheets: {}. A range is cells \
                         of one sheet; say which in the target: WITH (…, sheet = '<name>')",
                        short_name(path),
                        several.len(),
                        several.iter().map(|sh| format!("{:?}", sh.name)).collect::<Vec<_>>().join(", ")
                    ))))
                }
            }
        }
    };
    Some(DeclaredRanges::Read(
        target
            .ranges
            .iter()
            .enumerate()
            .map(|(i, a1)| DeclaredRange { sheet: sheet.clone(), a1: a1.clone(), ordinal: i as u32 + 1 })
            .collect(),
    ))
}

/// The frame a declared range is read with: its cells framed as a sheet of
/// their own, and under a declared header height its first rows, always —
/// the range says where the table begins, so no header is looked for.
fn range_frame(path: &Path, r: &DeclaredRange, target: &Target, limits: Limits) -> Result<ParseSpec, FitError> {
    let open = sniff::OpenSheet::open(path, &r.sheet, limits).map_err(FitError::Unreadable)?;
    let nothing = |why: String| {
        FitError::Declared(format!(
            "the target declares range {}, and {why} on sheet {:?} of {}. Correct the range, or \
             exclude the file",
            r.a1,
            r.sheet,
            short_name(path)
        ))
    };
    let (Some(((r0, c0), (r1, c1))), Some((u0, v0)), Some((u1, v1))) =
        (crate::spec::parse_a1_range(&r.a1).ok(), open.range.start(), open.range.end())
    else {
        return Err(nothing("there are no cells".into()));
    };
    let used = crate::spec::a1_text(((u0, v0), (u1, v1)));
    if r0 > u1 || c0 > v1 || r1 < u0 || c1 < v0 {
        return Err(nothing(format!("the sheet's cells are {used}: none are in it")));
    }
    if filled_in(&open, (r0..=r1.min(u1), c0..=c1.min(v1))) == 0 {
        return Err(nothing("every cell in it is empty".into()));
    }
    let mut draft = open
        .frame_block(r.a1.clone(), r.ordinal, limits)
        .with_context(|| format!("framing range {} of sheet {:?} of {}", r.a1, r.sheet, path.display()))
        .map_err(FitError::Unreadable)?;
    if let Some(height) = target.header_rows {
        let tail = draft
            .transforms
            .iter()
            .find_map(|t| match t {
                Transform::SkipRows { tail, .. } => Some(*tail),
                _ => None,
            })
            .unwrap_or(0);
        draft.notes.retain(|n| !sniff::is_skipped_leading_note(n));
        draft.transforms.retain(|t| !matches!(t, Transform::SkipRows { .. } | Transform::PromoteHeader { .. }));
        draft.transforms.insert(0, Transform::PromoteHeader { rows: height, join: " ".into() });
        if tail > 0 {
            draft.transforms.insert(0, Transform::SkipRows { head: 0, tail });
        }
    }
    Ok(draft)
}

/// Filled cells in an inclusive rectangle of sheet-absolute cells.
fn filled_in(
    open: &sniff::OpenSheet,
    (rows, cols): (std::ops::RangeInclusive<u32>, std::ops::RangeInclusive<u32>),
) -> usize {
    rows.map(|r| cols.clone().filter(|c| is_filled(open, r, *c)).count()).sum()
}

fn is_filled(open: &sniff::OpenSheet, row: u32, col: u32) -> bool {
    open.range
        .get_value((row, col))
        .is_some_and(|v| !crate::sample::render_cell(v).trim().is_empty())
}

/// Fit one declared range of a workbook, fully.
pub fn fit_range(path: &Path, r: &DeclaredRange, target: &Target, limits: Limits) -> Result<Fitted, FitError> {
    let draft = range_frame(path, r, target, limits)?;
    if target.header_rows.is_some() {
        return fit_with_frame(path, target, limits, draft, Rigour::Full);
    }
    fit_framed(path, target, limits, draft, Rigour::Full)
}

/// What lies around one declared range, for the member read from it.
#[derive(Debug, Clone, Default)]
pub struct Surroundings {
    pub notes: Vec<String>,
    pub review: Option<String>,
}

/// A range is written for the file as it was. Next year's edition has a row
/// more, and the range then ends inside the table: the rows past it would be
/// lost with nothing said. So the row directly above and below the range and
/// the column directly beside it are looked at, over the range's own width
/// and height. Two filled cells or more there ask a person, as a discarded
/// run of rows does; one is a title or a footnote and is noted. Cells of
/// another declared range are read, and do not count.
///
/// The first member also says which other rows of the sheet hold two cells
/// or more: a fourteenth table added under thirteen declared ones is a
/// table nobody reads.
pub fn range_surroundings(
    path: &Path,
    r: &DeclaredRange,
    all: &[DeclaredRange],
    limits: Limits,
) -> Result<Surroundings, FitError> {
    let open = sniff::OpenSheet::open(path, &r.sheet, limits).map_err(FitError::Unreadable)?;
    let (Some((u0, v0)), Some((u1, v1))) = (open.range.start(), open.range.end()) else {
        return Ok(Surroundings::default());
    };
    let rects: Vec<((u32, u32), (u32, u32))> =
        all.iter().filter_map(|d| crate::spec::parse_a1_range(&d.a1).ok()).collect();
    let Ok(((r0, c0), (r1, c1))) = crate::spec::parse_a1_range(&r.a1) else {
        return Ok(Surroundings::default());
    };
    let unread = |row: u32, col: u32| {
        is_filled(&open, row, col)
            && !rects.iter().any(|((a, b), (c, d))| (*a..=*c).contains(&row) && (*b..=*d).contains(&col))
    };
    let in_row = |row: u32| (c0..=c1.min(v1)).filter(|c| unread(row, *c)).count();
    let in_col = |col: u32| (r0..=r1.min(u1)).filter(|r| unread(*r, col)).count();
    let letter = crate::spec::col_letter;
    let mut sides: Vec<(String, usize)> = Vec::new();
    if r0 > 0 {
        sides.push((format!("row {}, directly above,", r0), in_row(r0 - 1)));
    }
    sides.push((format!("row {}, directly below,", r1 + 2), in_row(r1 + 1)));
    if c0 > 0 {
        sides.push((format!("column {}, directly to the left,", letter(c0 - 1)), in_col(c0 - 1)));
    }
    sides.push((format!("column {}, directly to the right,", letter(c1 + 1)), in_col(c1 + 1)));
    let said = |(at, n): &(String, usize)| {
        format!("{RANGE_EDGE}{}: {at} holds {n} filled cell(s) that are not read", r.a1)
    };
    let mut out = Surroundings::default();
    out.notes.extend(sides.iter().filter(|(_, n)| *n > 0).map(said));
    let asks: Vec<String> = sides.iter().filter(|(_, n)| *n >= 2).map(said).collect();
    if !asks.is_empty() {
        out.review = Some(format!(
            "{} — accept only if they are not part of this table (one that has grown needs a \
             longer range)",
            asks.join("; ")
        ));
    }
    if r.ordinal == 1 {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for row in u0..=u1 {
            if (v0..=v1).filter(|c| unread(row, *c)).take(2).count() < 2 {
                continue;
            }
            match runs.last_mut() {
                Some((_, end)) if *end + 1 == row => *end = row,
                _ => runs.push((row, row)),
            }
        }
        if !runs.is_empty() {
            const SHOWN: usize = 8;
            let listed: Vec<String> = runs
                .iter()
                .take(SHOWN)
                .map(|(a, b)| if a == b { format!("{}", a + 1) } else { format!("{}–{}", a + 1, b + 1) })
                .collect();
            out.notes.push(format!(
                "{RANGE_OUTSIDE}these rows of sheet {:?} hold two or more cells and are not read: \
                 {}{}",
                r.sheet,
                listed.join(", "),
                if runs.len() > SHOWN { format!(", and {} more run(s)", runs.len() - SHOWN) } else { String::new() }
            ));
        }
    }
    out.notes.push(format!(
        "{RANGE_READ}{} of sheet {:?} is read, as the target declares (ranges)",
        r.a1, r.sheet
    ));
    Ok(out)
}

/// The review reason a document read as one record carries when it holds an
/// empty array: the elimination never saw that array's reading, zero rows,
/// because an empty array has no header to bind — so the record reading of
/// a "no results" export is one plausible row of envelope data unless a
/// person says the document is the record. `None` for anything else,
/// including a record document with no empty array. One function for the
/// plan and for a reused sidecar, since the lock's acceptance carryover
/// compares the text.
pub fn empty_array_reason(spec: &ParseSpec, path: &Path, limits: Limits) -> Option<String> {
    if !matches!(spec.extraction, Extraction::Json { record: true, .. }) {
        return None;
    }
    let empties = sniff::empty_arrays_in(path, limits);
    if empties.is_empty() {
        return None;
    }
    let named: Vec<String> = empties.iter().map(|e| format!("`{e}`")).collect();
    Some(format!(
        "{} {} empty — zero records; this member is read as one record of the document's own \
         keys. Accept only if the document itself is the record",
        named.join(", "),
        if empties.len() == 1 { "is" } else { "are" }
    ))
}

fn fit_frames(path: &Path, target: &Target, limits: Limits) -> Result<Fitted, FitError> {
    // 1. The frame. What the sniffer knows about this file's *shape* is about
    //    the file, not about the columns anyone wants, so it is reused whole.
    //    Only its `columns` are discarded.
    let (draft, empty_array) = match sniff_draft(path, target, limits) {
        Ok(d) => (d, None),
        // Declined by the sniffer because its only arrays are empty (zero
        // records); the declared table may still bind the envelope's keys.
        Err(e) => match sniff::empty_array_record_frame(path, limits) {
            Some((d, empty)) => (d, Some(empty)),
            None => return Err(e),
        },
    };
    if let Some(empty) = empty_array {
        let mut fitted = fit_framed(path, target, limits, draft, Rigour::Full)?;
        let note = format!(
            "read as one record: the document's arrays are empty (`{empty}`, zero records), and the \
             declared table binds the document's own keys"
        );
        fitted.notes.push(note.clone());
        fitted.spec.notes.push(note);
        return Ok(fitted);
    }

    // A file with several possible frames — a JSON document with several
    // record arrays, a workbook with several sheets — makes the sniffer's
    // ranking of them a guess. The declared table turns the guess into a
    // search: try every candidate, and the answer is the one that fits —
    // provably, if it is alone in doing so.
    //
    // A root object has one more frame than its arrays: the document itself
    // as one record. It is tried first, so a refusal when nothing fits is
    // about the reading a one-object pile means; with no array in the
    // document it is the only frame, and needs no elimination.
    if let Extraction::Json { lines: false, pointer, record } = &draft.extraction {
        if *record || pointer.is_some() {
            let pointers = sniff::json_record_pointers(path, limits);
            if !pointers.is_empty() {
                let as_record = |d: &ParseSpec| {
                    let mut d = d.clone();
                    d.extraction = Extraction::Json { lines: false, pointer: None, record: true };
                    d
                };
                // The sniffer's own frame: its failure is the report when
                // nothing fits — for an API dump that is its array, whose
                // real gap the record frame's "no column binds" would bury.
                let ranked = match pointer {
                    Some(p) if !*record => pointers.iter().position(|q| q == p).map_or(0, |i| i + 1),
                    _ => 0,
                };
                let mut candidates = vec![(RECORD_FRAME.to_string(), as_record(&draft))];
                candidates.extend(pointers.iter().map(|ptr| {
                    let mut d = draft.clone();
                    d.extraction = Extraction::Json { lines: false, pointer: Some(ptr.clone()), record: false };
                    (ptr.clone(), d)
                }));
                return fit_by_elimination(
                    path,
                    target,
                    limits,
                    FrameCandidates {
                        what: format!(
                            "frames (the document as one record, and {} record array{})",
                            pointers.len(),
                            if pointers.len() == 1 { "" } else { "s" }
                        ),
                        field: JSON_FRAME_FIELDS,
                        total: candidates.len(),
                        ranked,
                        candidates,
                    },
                );
            }
        }
    }

    // A sheet that cannot even be framed (empty, say) is already eliminated;
    // `total` still counts it, because "of 3 sheets, only one produces the
    // declared table" is the true claim.
    if let Some((names, candidates)) = sheet_candidates(path, &draft, limits) {
        if !candidates.is_empty() {
            return fit_by_elimination(
                path,
                target,
                limits,
                FrameCandidates { what: "sheets".into(), field: "sheet_name", total: names.len(), ranked: 0, candidates },
            );
        }
    }

    fit_framed(path, target, limits, draft, Rigour::Full)
}

/// Every sheet name in the order they are tried, and the ones that could be
/// framed, each with its draft.
type SheetCandidates = (Vec<String>, Vec<(String, ParseSpec)>);

/// A workbook's sheets, each framed on its own: the sniffer's pick first (so
/// a failure message is about the sheet the user would have been shown),
/// then the rest in workbook order. `None` when the file is not a workbook
/// with several sheets.
fn sheet_candidates(
    path: &Path,
    draft: &ParseSpec,
    limits: Limits,
) -> Option<SheetCandidates> {
    let Extraction::Excel { sheet_name, .. } = &draft.extraction else { return None };
    let shapes = crate::engine::excel_sheet_shapes(path, limits).unwrap_or_default();
    if shapes.len() <= 1 {
        return None;
    }
    let mut names: Vec<String> = Vec::with_capacity(shapes.len());
    if let Some(picked) = sheet_name {
        names.push(picked.clone());
    }
    for sh in &shapes {
        if !names.contains(&sh.name) {
            names.push(sh.name.clone());
        }
    }
    let candidates = names
        .iter()
        .filter_map(|n| sniff::frame_excel_sheet(path, n, limits).ok().map(|d| (n.clone(), d)))
        .collect();
    Some((names, candidates))
}

/// The frame the sniffer gives this file — what `fit()` starts from.
fn sniff_draft(path: &Path, target: &Target, limits: Limits) -> Result<ParseSpec, FitError> {
    let declared = text_reading(path, target, limits)?;
    let mut sample = crate::sample::build_as(path, 16 * 1024, limits, declared.and_then(|d| d.read_as))
        .with_context(|| format!("sampling {}", path.display()))
        .map_err(FitError::Unreadable)?;
    sample.format = file_format(path, target);
    Ok(sniff::sniff_framed(path, &sample, limits, sniff::FrameOpts { sniff: verify_opts(target), declared })
        .with_context(|| format!("framing {}", path.display()))
        .map_err(FitError::Unreadable)?
        .spec)
}

/// Which sheets of a workbook produce the declared table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetDiscovery {
    /// Every sheet, counting ones that could not even be framed.
    pub total: usize,
    /// In the workbook's order. Each passed the cheap gates (`Rigour::Gates`).
    pub fitting: Vec<String>,
    /// The rest, in the same order: could not be framed, or did not fit.
    pub rejected: Vec<String>,
    /// Those of `rejected` that hold a table which passes the gates but whose
    /// reading is a person's to confirm: several blocks pass, or one does and
    /// something table-shaped was discarded beside it. Only under a target
    /// that binds by name — a positional one is passed by a footnote block.
    /// The pile reads such a sheet, with its reviews, when it is the only
    /// one and no sheet fits outright; alone it never makes a sheet "fit".
    pub reviewable: Vec<String>,
}

/// Ask a workbook which of its sheets pass the gates against `target`,
/// without choosing between them. `None` for a file that is not a workbook
/// with several sheets — the plain-member case, which `fit`/`plan` handle.
pub fn discover_sheets(
    path: &Path,
    target: &Target,
    limits: Limits,
) -> Result<Option<SheetDiscovery>, FitError> {
    // The workbook question is asked first, and cheaply. Sniffing the file
    // to find out whether it is a multi-sheet workbook meant every member of
    // every fit paid a whole-file type verification — seconds per member on
    // a plain CSV, for an answer `excel_sheet_shapes` gives in milliseconds
    // and gives as `Err` for anything that is not a workbook at all.
    let Ok(shapes) = crate::engine::excel_sheet_shapes(path, limits) else { return Ok(None) };
    if shapes.len() <= 1 {
        return Ok(None);
    }
    let mut fitting = Vec::new();
    let mut rejected = Vec::new();
    let mut reviewable = Vec::new();
    for sh in &shapes {
        // A sheet that cannot even be framed (empty, say) is rejected here;
        // `total` still counts it, because "of 3 sheets, only one produces
        // the declared table" is the true claim.
        // One workbook open per sheet in this pass: the whole-sheet frame
        // and every block's come from the same range.
        let Ok(open) = sniff::OpenSheet::open(path, &sh.name, limits) else {
            rejected.push(sh.name.clone());
            continue;
        };
        let whole = open
            .frame_whole(limits)
            .ok()
            .map(|d| fit_framed(path, target, limits, d, Rigour::Gates).is_ok())
            .unwrap_or(false);
        // A sheet that is one table under a banner fits only through its
        // block: the whole sheet's frame binds `col_N`, the block's binds
        // the header. It is still that sheet's table, so the sheet
        // passes, and `expand_units` finds the block again — but only
        // when the block is proved by elimination (exactly one passes,
        // nothing table-shaped discarded). Sheet expansion asks nobody,
        // so it must not rest on a split that itself waits on a person:
        // admitting a sheet whenever *some* block passed let a footnote
        // block bind a positional target and made a member of it.
        let (passes, asks) = if whole || target.sections().is_some() {
            // Under declared section labels a sheet is one table: the blank
            // rows in it part sections, and its blocks are not tried.
            (whole, false)
        } else {
            let g = gate_sheet(path, &open, target, limits).regions;
            let proved = g.windows.len() == 1 && g.table_shaped().next().is_none();
            (proved, !proved && !g.windows.is_empty() && target.names_a_column())
        };
        if passes {
            fitting.push(sh.name.clone())
        } else {
            if asks {
                reviewable.push(sh.name.clone());
            }
            rejected.push(sh.name.clone())
        }
    }
    Ok(Some(SheetDiscovery { total: shapes.len(), fitting, rejected, reviewable }))
}

/// Fit one named sheet of a workbook, fully.
pub fn fit_sheet(path: &Path, sheet: &str, target: &Target, limits: Limits) -> Result<Fitted, FitError> {
    let draft = sniff::frame_excel_sheet(path, sheet, limits)
        .with_context(|| format!("framing sheet {sheet:?} of {}", path.display()))
        .map_err(FitError::Unreadable)?;
    fit_framed(path, target, limits, draft, Rigour::Full)
}

/// Fit one region — one of several tables stacked in a file or a sheet —
/// fully, in the frame [`region_frame`] finds for the block's own rows:
/// the frame the gates judged when [`gated_regions`] let the block through.
pub fn fit_region(
    path: &Path,
    sheet: Option<&str>,
    window: crate::spec::RowWindow,
    target: &Target,
    limits: Limits,
) -> Result<Fitted, FitError> {
    let open = match sheet {
        Some(s) => Some(sniff::OpenSheet::open(path, s, limits).map_err(FitError::Unreadable)?),
        None => None,
    };
    let declared = match sheet {
        Some(_) => None,
        None => text_reading(path, target, limits)?,
    };
    let opts = sniff::FrameOpts { sniff: verify_opts(target), declared };
    let draft = region_frame(path, open.as_ref(), window, opts, limits)?;
    fit_framed(path, target, limits, draft, Rigour::Full)
}

fn verify_opts(target: &Target) -> sniff::SniffOpts {
    sniff::SniffOpts { verify: target.verify == Verify::Full }
}

/// The frame one block is read with, found from the block's own rows.
///
/// For text (`sheet: None`) the block is sniffed as its own file
/// (`sniff::sniff_text_block`) and the result carries the window: every
/// transform it proposes is already relative to the block, which is how a
/// window's transforms act. For a sheet, the block's rows become an A1
/// `range` ([`block_a1`]) and are framed as a sheet of their own, from the
/// sheet already open. Reusing the whole file's or sheet's frame instead —
/// the first cut — let a banner above the table choose the separator (a
/// comma in a title) and count itself into a `skip_rows` that, inside the
/// block, skipped the header and the data.
pub(crate) fn region_frame(
    path: &Path,
    sheet: Option<&sniff::OpenSheet>,
    window: crate::spec::RowWindow,
    opts: sniff::FrameOpts,
    limits: Limits,
) -> Result<ParseSpec, FitError> {
    match sheet {
        Some(open) => {
            let a1 = block_a1(open.range.start().unwrap_or((0, 0)), open.range.width(), window);
            open.frame_block(a1, window.ordinal, limits)
                .with_context(|| {
                    format!("framing block {} of sheet {:?} of {}", window.ordinal, open.name, path.display())
                })
                .map_err(FitError::Unreadable)
        }
        None => {
            let mut d = sniff::sniff_text_block(path, window, limits, opts).map_err(FitError::Unreadable)?;
            match &mut d.extraction {
                Extraction::Delimited { region, .. } => *region = Some(window),
                other => {
                    return Err(FitError::Unreadable(anyhow::anyhow!(
                        "block {} of {} framed as {}; region splitting is only implemented for \
                         delimited text and excel sheets",
                        window.ordinal,
                        path.display(),
                        other.format_name()
                    )))
                }
            }
            Ok(d)
        }
    }
}

/// What [`frame_blocks`] found: the regions with every adoption applied
/// and, beside each window, its frame (`None` if it could not be framed)
/// and the note an adoption over a header that read like data carries.
pub(crate) struct FramedBlocks {
    pub regions: engine::Regions,
    pub frames: Vec<Option<ParseSpec>>,
    pub over_data: Vec<Option<String>>,
    /// Whether each window adopted a header run above it.
    pub adopted: Vec<bool>,
    /// For a block whose own frame promoted a header that reads like data,
    /// with a header run above that `fit` would adopt over it but a draft
    /// does not ([`Adoption::Draft`]): that run's length in rows.
    pub declined: Vec<Option<u64>>,
}

/// Who is framing the blocks, which decides what may be adopted.
pub(crate) enum Adoption<'a> {
    /// `fit`: an adopted frame must pass these gates against the target,
    /// and may replace a promoted header that reads like data — the member
    /// then waits on a person, since that is a reading, not a proof.
    ///
    /// The second function may replace the frame sniffed for the adopted
    /// window with one that reads it ([`searched_frame`]): a header run of
    /// *values* (`STATE | 2008 | …`) is a row the sniffer reads as data.
    Fit(&'a dyn Fn(&ParseSpec) -> bool, &'a dyn Fn(&ParseSpec) -> Option<ParseSpec>),
    /// `draft`: no target to gate with, and never over a promoted header.
    /// A title line over a year-headed table (`Sales report;Q1 2025` over
    /// `State;2024`) is mechanically the adopted shape; adopting there
    /// drafted the title's cells as the columns, and the unedited draft
    /// then fit — no gate refuses a target drawn from the very frame it
    /// gates — and served `State | 2024` as a row.
    Draft,
}

/// What a draft makes of one block ([`FramedBlocks::draft_kind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DraftKind {
    /// A table: draft its columns.
    Table,
    /// No header of its own: no `fit` candidate, skipped.
    Headless,
    /// Its promoted header reads like data and a header run of title lines
    /// and a header sits above it, which `fit` adopts against a target
    /// naming those columns: the file is drafted whole.
    UnderHeaderRun,
}

impl FramedBlocks {
    /// What a draft makes of block `i`. A table needs a promoted header, as
    /// a `fit` candidate does. One that reads like data is the hard case: on
    /// a text file it is drafted from the block's own frame, exactly as
    /// before header runs (`State;2024` under a title line is a header);
    /// on a sheet it is not a table (`Alabama | 88165 | …`; sheets were
    /// drafted whole before they were split); and under a header run of
    /// title lines and a header — the official-statistics body — the file
    /// is drafted whole, since its blocks are no tables a draft can declare
    /// from, while a by-name target still binds them through that run.
    pub(crate) fn draft_kind(&self, i: usize, sheet: bool) -> DraftKind {
        match self.frames[i].as_ref().filter(|f| promotes_header(f)) {
            None => DraftKind::Headless,
            Some(_) if self.adopted[i] => DraftKind::Table,
            Some(f) if header_is_plausible(f) => DraftKind::Table,
            Some(_) if self.declined[i].is_some_and(|rows| rows >= 2) => DraftKind::UnderHeaderRun,
            Some(_) if sheet => DraftKind::Headless,
            Some(_) => DraftKind::Table,
        }
    }
}

/// Frame every block of `regions`, adopting the header run above a block
/// that has no plausible header of its own.
///
/// Adoption asks the frame first. The run directly above a block whose last
/// row is as wide as the block ([`engine::Regions::header_run`]) — a header
/// cut off by a blank row, or title lines and the header in one run — is
/// taken into the block's window when the block's own frame promoted no
/// header, or promoted one that reads like data ([`header_is_plausible`]:
/// `Alabama | 88165 | …` over numbers), and only when the adopted frame's
/// header ends on the run's last row: the frame skips the title lines and
/// promotes the header exactly as a whole-file sniff would. Adopting
/// regardless — the first cut, done on widths alone before any frame
/// existed — made `Meier;Bern` the header of a `Name;City` table and
/// `Name|City` a data row, with no note. Replacing a promoted header that
/// read like data is `fit`'s only ([`Adoption`]) and carries a review
/// reason naming the row now read as data: that is the literal reading of
/// the contrived `Kanton;Betrag` / `Region;2024` layout, and the wrong one
/// of a title line over a year-headed table, and nothing mechanical tells
/// them apart.
///
/// An adopted frame must pass `fit`'s gates (`draft` has none). An adoption
/// that fails them falls back to the rule before header runs: a one-row
/// run is adopted by a block whose own frame promoted no header, whenever
/// the adopted frame promotes one.
pub(crate) fn frame_blocks(
    path: &Path,
    sheet: Option<&sniff::OpenSheet>,
    regions: &engine::Regions,
    opts: sniff::FrameOpts,
    limits: Limits,
    adoption: Adoption,
) -> FramedBlocks {
    let mut r = regions.clone();
    let mut frames: Vec<Option<ParseSpec>> = Vec::with_capacity(r.windows.len());
    let mut over_data: Vec<Option<String>> = Vec::with_capacity(r.windows.len());
    let mut took: Vec<bool> = Vec::with_capacity(r.windows.len());
    let mut declined: Vec<Option<u64>> = Vec::with_capacity(r.windows.len());
    let mut i = 0;
    while i < r.windows.len() {
        let own = region_frame(path, sheet, r.windows[i], opts, limits).ok();
        let own_header = own.as_ref().filter(|f| promotes_header(f));
        if !own_header.is_some_and(header_is_plausible) {
            if let Some(h) = r.header_run(i) {
                let (start, rows) = r.header_run_span(i, h);
                let adopted = crate::spec::RowWindow { start, ..r.windows[i] };
                let framed = region_frame(path, sheet, adopted, opts, limits).ok();
                let framed = match &adoption {
                    Adoption::Fit(_, reframe) => framed.map(|f| reframe(&f).unwrap_or(f)),
                    Adoption::Draft => framed,
                };
                let ends_on_run = framed.as_ref().is_some_and(|f| header_end(f) == Some(rows));
                // An adopted frame is gated a second time by `gate_regions`;
                // that costs time, not correctness.
                let by_run = ends_on_run
                    && match &adoption {
                        Adoption::Fit(passes, _) => framed.as_ref().is_some_and(passes),
                        Adoption::Draft => own_header.is_none(),
                    };
                let pending_decline = (ends_on_run && own_header.is_some() && !by_run).then_some(rows);
                let by_line = own_header.is_none()
                    && matches!(h, engine::HeaderRun::Dropped(_))
                    && rows == 1
                    && framed.as_ref().is_some_and(promotes_header);
                if let (Some(f), true) = (framed, by_run || by_line) {
                    let note = if by_run {
                        own_header.and_then(|o| read_as_data_reason(r.windows[i].start, o, start, rows))
                    } else {
                        None
                    };
                    let j = r.adopt(i, h);
                    frames.truncate(j);
                    over_data.truncate(j);
                    took.truncate(j);
                    declined.truncate(j);
                    frames.push(Some(f));
                    over_data.push(note);
                    took.push(true);
                    declined.push(None);
                    i = j + 1;
                    continue;
                }
                if let Some(rows) = pending_decline {
                    frames.push(own);
                    over_data.push(None);
                    took.push(false);
                    declined.push(Some(rows));
                    i += 1;
                    continue;
                }
            }
        }
        frames.push(own);
        over_data.push(None);
        took.push(false);
        declined.push(None);
        i += 1;
    }
    FramedBlocks { regions: r, frames, over_data, adopted: took, declined }
}

/// Where a frame's header ends, in rows of the table it reads: the rows a
/// `skip_rows` removed ahead of the `promote_header`, plus the header's
/// own. `None` for a frame with no header, or with anything else before it.
fn header_end(frame: &ParseSpec) -> Option<u64> {
    let mut skipped = 0u64;
    for t in &frame.transforms {
        match t {
            Transform::SkipRows { head, .. } => skipped += u64::from(*head),
            Transform::PromoteHeader { rows, .. } => return Some(skipped + u64::from(*rows)),
            _ => return None,
        }
    }
    None
}

/// The review reason a block carries when the header run above it replaced
/// a header its own frame promoted that read like data: that row is read as
/// data, which a person confirms.
fn read_as_data_reason(block_start: u64, own: &ParseSpec, run_start: u64, rows: u64) -> Option<String> {
    let promoted = header_end(own)? - own.transforms.iter().find_map(|t| match t {
        Transform::PromoteHeader { rows, .. } => Some(u64::from(*rows)),
        _ => None,
    })?;
    let cells: Vec<&str> = own.columns.iter().filter_map(|c| c.source.as_deref()).collect();
    let shown = if cells.len() > 2 { format!("{} | …", cells[..2].join(" | ")) } else { cells.join(" | ") };
    Some(format!(
        "row {} (`{shown}`){ADOPTED_OVER_DATA}{}–{} — accept only if that row is data, not this \
         table's header",
        block_start + promoted + 1,
        run_start + 1,
        run_start + rows
    ))
}

/// The middle of [`read_as_data_reason`]'s text.
const ADOPTED_OVER_DATA: &str = " is read as data under the header adopted from lines ";

/// The blocks of `regions` that pass the cheap gates against `target`
/// (`Rigour::Gates`, as [`discover_sheets`] asks of a sheet), in the frame
/// [`fit_region`] will later fit: only those are members. The design's
/// table is keyed on "blocks that pass the gates"; every other run of three
/// rows — a title banner, a footnote block, a recap, any block whose frame
/// promoted no header — is a run nothing reads, named on the members that
/// remain, and a person's question only when it is data-like
/// ([`engine::Regions::gated`]).
fn gate_regions(
    path: &Path,
    sheet: Option<&sniff::OpenSheet>,
    regions: &engine::Regions,
    target: &Target,
    limits: Limits,
) -> GatedRegions {
    if regions.windows.is_empty() {
        return GatedRegions { regions: regions.clone(), ..Default::default() };
    }
    let gates = |d: ParseSpec| {
        fit_framed(path, target, limits, d, Rigour::Gates)
            .ok()
            // A block that binds none of the declared columns is not the
            // table: with every column declared absent-allowed it "fit" by
            // filling each with NULL, a member of rows of nothing.
            .is_some_and(|f| f.spec.columns.iter().any(|c| c.source.is_some()))
    };
    // A file the declared encoding refuses is refused where it is fitted
    // (`fit`, `fit_region`); here its blocks are only candidates.
    let declared = match sheet {
        Some(_) => None,
        None => text_reading(path, target, limits).ok().flatten(),
    };
    let opts = sniff::FrameOpts { sniff: verify_opts(target), declared };
    let FramedBlocks { regions: framed, frames, over_data, .. } =
        frame_blocks(path, sheet, regions, opts, limits, Adoption::Fit(&|f| gates(f.clone()), &|f| searched_frame(path, target, limits, f)));
    let mut headed_unfit = Vec::new();
    let mut header_like_data = Vec::new();
    let mut adopted_over_data = Vec::new();
    let passed: Vec<bool> = frames
        .into_iter()
        .zip(&framed.windows)
        .zip(over_data)
        .map(|((f, w), note)| {
            // Under a declared header height a block is a table when the
            // declared header is found in it: the sniffer's own frame
            // promotes one row at most, whatever the block holds.
            let f = match (target.header_rows, f) {
                (Some(_), Some(f)) if !frame_is_declared(target, &f) => searched_frame(path, target, limits, &f),
                (_, f) => f,
            };
            let headed = f.filter(promotes_header);
            let plausible = headed.as_ref().map(header_is_plausible);
            let ok = headed.is_some_and(gates);
            if let (true, Some(n)) = (ok, note) {
                adopted_over_data.push((w.start, n));
            }
            if !ok {
                match plausible {
                    Some(true) => headed_unfit.push(*w),
                    Some(false) => header_like_data.push(*w),
                    None => {}
                }
            }
            ok
        })
        .collect();
    GatedRegions { regions: framed.gated(&passed), headed_unfit, header_like_data, adopted_over_data, used_start_row: None }
}

/// Whether a block's promoted header is plausible as a header: none of its
/// cells parses as a number over a column whose body the frame typed
/// numeric. `Alabama | 88165 | 0 | n/a | n/a` over numbers is a data row the
/// sniffer read as labels; `Name;City` over text is a header. So is
/// `STATE;2008;2009` over numbers, honestly — by this test it reads as
/// data. Used to decide whether a whole-file read is asked about, and
/// whether a block adopts the header run above it ([`frame_blocks`]); it
/// never by itself makes a block a candidate (that is the sniffer's
/// promotion, [`promotes_header`]).
pub(crate) fn header_is_plausible(frame: &ParseSpec) -> bool {
    let number = |s: &str| {
        let t: String = s.trim().chars().filter(|c| !matches!(c, '\'' | ' ' | '_')).collect();
        !t.is_empty() && t.replace(',', ".").parse::<f64>().is_ok()
    };
    !frame.columns.iter().any(|c| {
        matches!(c.dtype, DType::Int64 | DType::Float64 | DType::Decimal { .. })
            && c.source.as_deref().is_some_and(number)
    })
}

/// What gating a file's or sheet's split found.
#[derive(Debug, Clone, Default)]
pub struct GatedRegions {
    /// The blocks that passed, as members, with everything else dropped.
    pub regions: engine::Regions,
    /// Blocks with a plausible header of their own that did not pass. When
    /// no block passes, the file is read whole; if the split saw a headed
    /// table there that is a judgement, not a proof (`report::expand_units`
    /// asks it of a by-name target).
    pub headed_unfit: Vec<crate::spec::RowWindow>,
    /// Blocks the sniffer gave a header that reads like data
    /// ([`header_is_plausible`]) and that did not pass: noted, not asked.
    pub header_like_data: Vec<crate::spec::RowWindow>,
    /// For a block that passed with a header run adopted in place of a
    /// promoted header that read like data: its window's first line (which
    /// gating leaves unchanged) and the review reason saying that row is
    /// read as data.
    pub adopted_over_data: Vec<(u64, String)>,
    /// For a sheet: the 0-based sheet row its used range starts at, which
    /// every window above counts from — so a caller can say a block's rows
    /// as the sheet's own A1 rows without reopening the workbook.
    pub used_start_row: Option<u64>,
}

/// [`gate_regions`] over a sheet already open.
fn gate_sheet(path: &Path, open: &sniff::OpenSheet, target: &Target, limits: Limits) -> GatedRegions {
    gate_regions(path, Some(open), &engine::regions_of_range(&open.range), target, limits)
}

/// The members a file or sheet splits into: its blocks that have a header
/// and pass the gates against `target`, with everything else as dropped
/// runs. A sheet is opened once per discovery and gating pass, for the split
/// and every block's frame.
pub fn gated_regions(path: &Path, sheet: Option<&str>, target: &Target, limits: Limits) -> GatedRegions {
    match sheet {
        Some(s) => sniff::OpenSheet::open(path, s, limits)
            .map(|open| GatedRegions {
                used_start_row: Some(open.range.start().map_or(0, |(row, _)| u64::from(row))),
                ..gate_sheet(path, &open, target, limits)
            })
            .unwrap_or_default(),
        None => engine::regions_of(path, None, limits)
            .map(|r| gate_regions(path, None, &r, target, limits))
            .unwrap_or_default(),
    }
}

/// Whether a block's frame found a header of its own. Only such a block is
/// a candidate: a blank row proves a boundary, but a header is what tells
/// one block from its neighbours, and a headerless run of rows is
/// indistinguishable from more rows of the table above it. Bound by
/// position alone (`col_N`), a banner or a two-cell footnote block passed
/// a positional target's gates and stood in for the sheet; the honest
/// reading of a file with no headed block is the file whole.
fn promotes_header(frame: &ParseSpec) -> bool {
    frame.transforms.iter().any(|t| matches!(t, Transform::PromoteHeader { .. }))
}

/// The A1 address of one block of a sheet: the window's rows, which
/// `regions_of` counts within the used range, offset by the used range's
/// own start, over its column span. The one place that computes it, so the
/// frame a block is fitted with and the check that a reused sidecar still
/// reads that block cannot disagree about which cells it is.
pub(crate) fn block_a1(used_start: (u32, u32), used_width: usize, window: crate::spec::RowWindow) -> String {
    let first_col = crate::spec::col_letter(used_start.1);
    let last_col = crate::spec::col_letter(used_start.1 + used_width.saturating_sub(1) as u32);
    format!(
        "{first_col}{}:{last_col}{}",
        used_start.0 + window.start as u32 + 1,
        used_start.0 + window.end as u32
    )
}

/// [`block_a1`] for a sheet read from disk.
pub(crate) fn region_a1(path: &Path, sheet: &str, window: crate::spec::RowWindow, limits: Limits) -> anyhow::Result<String> {
    let mut wb = engine::open_workbook(path, &limits)?;
    let r = engine::checked_worksheet_range(&mut wb, sheet, &limits)?;
    Ok(block_a1(r.start().unwrap_or((0, 0)), r.width(), window))
}

/// The sentence a single-file refusal needs when the file it was asked
/// about is really several tables stacked at blank rows: `fit()` reads the
/// file as one table, so its gaps are about a header read as data rather
/// than about the columns. Only called on a refusal, so an ordinary fit
/// pays nothing for it; `None` for a file with no split and for anything
/// that cannot be read.
pub fn stacked_note(path: &Path, target: &Target, target_file: &Path, limits: Limits) -> Option<String> {
    let sheet = region_read_hint(path, None, target, limits)?;
    // Only blocks that pass the gates are tables the pile would make
    // members of; a banner and a footnote block are not "stacked tables".
    let n = gated_regions(path, sheet.as_deref(), target, limits).regions.windows.len();
    (n >= 2).then(|| {
        format!(
            "{} holds {n} stacked tables, split at blank rows, and `tdy fit TARGET FILE` \
             reads a file as one table. Fit the pile instead — `tdy fit {}` — which makes \
             each block its own member, `{}#1` … `{}#{n}`, each waiting on a person.",
            path.display(),
            target_file.display(),
            short_name(path),
            short_name(path),
        )
    })
}

/// A path as a member reference spells it: its file name.
fn short_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// The sheet name a region read of this unit should use: the unit's own
/// sheet when it has one (`Some(Some(name))`), else — for a plain member
/// that happens to be a single-sheet workbook — that workbook's only sheet,
/// because `regions_of`/`fit_region` need to know which sheet even though a
/// plain unit's own name never carries it (only a sheet that was itself
/// expanded into a member does — see `report::expand_units`).
/// `Some(None)` means read the file as text; `None` means a workbook with
/// several sheets whose member is not tied to one of them, so nothing here
/// can say which is meant and no region discovery should run at all.
pub(crate) fn region_read_hint(path: &Path, sheet: Option<&str>, target: &Target, limits: Limits) -> Option<Option<String>> {
    // Declared ranges are the members (`report::expand_units`).
    if declared_ranges(path, target, limits).is_some() {
        return None;
    }
    // A target that declares section labels says its members are one table
    // written in sections. Blank rows part the sections, and a section has
    // no header of its own: split, only the first would pass the gates and
    // the rest would be dropped runs.
    if target.sections().is_some() {
        return None;
    }
    if let Some(s) = sheet {
        return Some(Some(s.to_string()));
    }
    // The declared format, not what calamine can be made to parse, decides
    // whether this file is opened as a workbook: a text file's own bytes are
    // never a legitimate reason to ask calamine anything, and relying on the
    // workbook opener to fail fast on a non-Excel file is a *cost* assumption
    // dressed up as a correctness one — `sample::guess_format` reads only the
    // extension, no I/O, and is the same predicate `draft` uses for exactly
    // this decision.
    // A JSON document is never split: a blank line inside pretty-printed
    // JSON is not a table boundary, and a document's frames are its record
    // and its arrays, which `fit` eliminates between itself.
    match file_format(path, target) {
        crate::sample::FormatGuess::Excel => {}
        crate::sample::FormatGuess::Json => return None,
        _ => return Some(None),
    }
    match engine::excel_sheet_shapes(path, limits) {
        Ok(shapes) if shapes.len() == 1 => Some(Some(shapes[0].name.clone())),
        Ok(_) => None,
        Err(_) => Some(None),
    }
}

/// The label of a JSON document's record frame among its candidates.
const RECORD_FRAME: &str = "the document as one record";

/// The `field` of a JSON root object's frames: either setting settles it.
const JSON_FRAME_FIELDS: &str = "record or pointer";

/// One candidate as the sidecar setting that would choose it by hand.
pub(crate) fn frame_setting(field: &str, choice: &str) -> String {
    if choice == RECORD_FRAME {
        return "record = true".into();
    }
    let field = field.rsplit(" or ").next().unwrap_or(field);
    format!("{field} = {choice:?}")
}

/// The enumerable frames of one file, labelled for the messages.
struct FrameCandidates {
    /// What kind of thing is being chosen between: "sheets", or a JSON
    /// document's record frame and record arrays.
    what: String,
    /// The sidecar field that would settle it by hand.
    field: &'static str,
    /// How many frames exist, counting ones already eliminated at framing.
    total: usize,
    /// Which candidate is the sniffer's own frame: among failures that bound
    /// equally many declared columns, its error is the one reported.
    ranked: usize,
    candidates: Vec<(String, ParseSpec)>,
}

/// A plan and where it came from, for the sidecar's provenance.
#[derive(Debug)]
pub struct Planned {
    pub fitted: Fitted,
    pub method: crate::spec::InferenceMethod,
    pub model: Option<String>,
}

/// Plan `path` onto `target`, escalating to the configured model for the
/// *frame only* when deterministic planning fails.
///
/// The escalation asks the model one question — how is this file laid out? —
/// and checks everything it answers: the frame is re-planned with
/// [`fit_framed`], so columns are bound by the declared names, types are
/// proved with the executor's own functions, and the whole file is verified.
/// What cannot be checked is whether this frame is the only reading of the
/// file, which is exactly what elimination proves when the candidates are
/// enumerable and the model is not consulted. A model-proposed frame is
/// therefore a *judgement*, and the plan carries a review reason naming the
/// model and the frame, so `dataset()` refuses it until a human accepts.
///
/// Failures a frame cannot cure never reach the model: an ambiguous
/// separator, date order, binding or frame stays refused until it is
/// *declared*, because a model resolving a proven ambiguity would be a guess
/// with better manners.
pub async fn plan(
    path: &Path,
    target: &Target,
    cfg: &crate::config::Config,
    progress: Option<&crate::progress::Sink>,
) -> Result<Planned, FitError> {
    let heuristic = InferenceMethod::Heuristic;
    match fit(path, target, cfg.limits) {
        Ok(fitted) => Ok(Planned { fitted, method: heuristic, model: None }),
        // A declared range is the frame: a model's would not conform.
        Err(e)
            if cfg.backend != crate::config::Backend::None
                && frame_could_help(&e)
                && declared_ranges(path, target, cfg.limits).is_none() =>
        {
            match fit_with_model(path, target, cfg, progress).await {
                Ok(planned) => Ok(planned),
                // The deterministic failure is the representative one: it
                // names the gaps in the user's own terms. But the model
                // path's own failure is still worth a line — "the model was
                // asked and its frame did not survive the gates" reads very
                // differently from "no backend was consulted".
                Err(m) => {
                    eprintln!(
                        "note: {} proposed a frame for {} and it did not survive the \
                         gates: {m}",
                        cfg.model,
                        path.display()
                    );
                    Err(e)
                }
            }
        }
        Err(e) => Err(e),
    }
}

/// Could a different reading of the file's *layout* cure this failure?
fn frame_could_help(e: &FitError) -> bool {
    match e {
        // Framing failed outright, or columns were not found / not typable —
        // both are what a wrong frame looks like from the outside.
        FitError::Unreadable(_) => true,
        // A long-form diagnosis is the opposite of a wrong frame: the
        // planner found the column whose values are the declared names,
        // which it could only do with the right one. Another frame would
        // cost a request to say the same thing, then gate a correct refusal
        // behind a review reason.
        FitError::Gaps(gaps) => gaps.iter().all(|g| {
            matches!(
                g,
                Gap::NoCandidate { long_form: None, .. } | Gap::Untypable { .. }
            )
        }),
        // Proven ambiguities are settled by declarations, never by a model.
        FitError::AmbiguousFrame { .. } => false,
        FitError::Rejected(_) | FitError::DryRun(_) | FitError::Declared(_) => false,
    }
}

/// Ask the configured model for a frame, and prove everything else.
async fn fit_with_model(
    path: &Path,
    target: &Target,
    cfg: &crate::config::Config,
    progress: Option<&crate::progress::Sink>,
) -> Result<Planned, FitError> {
    let declared = text_reading(path, target, cfg.limits)?;
    let mut sample = crate::sample::build_as(path, 16 * 1024, cfg.limits, declared.and_then(|d| d.read_as))
        .with_context(|| format!("sampling {}", path.display()))
        .map_err(FitError::Unreadable)?;
    sample.format = file_format(path, target);
    if cfg.is_remote() {
        crate::progress::emit(
            progress,
            crate::progress::Event::Consulting {
                path: path.display().to_string(),
                backend: cfg.backend.label().to_string(),
                model: cfg.model.clone(),
                bytes: sample.sampled_bytes,
            },
        );
    }
    // The binder matches by name, so the names are part of the contract and
    // are stated outright: a model that frames the file perfectly but calls
    // the first capture group `timestamp` when the declaration says `day`
    // has failed for a reason it was never told about.
    let required: Vec<String> = target
        .columns
        .iter()
        .map(|c| {
            if c.matches.is_empty() {
                format!("`{}`", c.name)
            } else {
                format!("`{}` (or one of: {})", c.name, c.matches.join(", "))
            }
        })
        .collect();
    let base_hint = format!(
        "This file must land on a DECLARED table. Your job is only the FRAME: the \
         extraction settings and structural transforms (skip_rows, promote_header, sheet, \
         pointer, regex with NAMED capture groups, ...) that expose the columns. Do not \
         worry about output types — the columns you emit will be discarded and re-derived \
         from the declaration — but the header (or capture-group names) your frame \
         exposes MUST be exactly these, spelled exactly so: {}.\n\nThe declaration:\n\n{}",
        required.join(", "),
        target.sql
    );

    // Two rounds: a frame that executes but exposes the wrong header is a
    // correctable mistake, and the gap report is precisely the correction —
    // the same shape as infer's own retry loop, one level up.
    let mut extra = String::new();
    let mut last: Option<FitError> = None;
    for _ in 0..2 {
        let hint = format!("{base_hint}{extra}");
        let inferred = crate::infer::infer_spec(cfg, path, &sample, None, Some(&hint))
            .await
            .map_err(FitError::Unreadable)?;

        let mut frame = ParseSpec {
            extraction: inferred.spec.extraction,
            transforms: inferred.spec.transforms,
            columns: Vec::new(),
            confidence: None,
            notes: Vec::new(),
        };
        // The encoding is the declaration's to say, not the model's.
        if let Some(d) = declared {
            sniff::apply_declared(&mut frame, d);
        }
        match fit_framed(path, target, cfg.limits, frame, Rigour::Full) {
            Ok(mut fitted) => {
                // Everything below the frame is proved; the frame itself is
                // one model's reading of the file, and nothing established
                // that it is the only one.
                let reason = llm_frame_reason(&fitted.spec, &inferred.model);
                fitted.review = Some(match fitted.review.take() {
                    Some(prev) => format!("{prev}; {reason}"),
                    None => reason,
                });
                return Ok(Planned {
                    fitted,
                    method: InferenceMethod::Llm,
                    model: Some(inferred.model),
                });
            }
            Err(e) => {
                extra = format!(
                    "\n\nYour previous frame executed but did not expose the declared \
                     columns. The planner reported:\n{e}\nFix the frame so the exposed \
                     names match the declaration exactly."
                );
                last = Some(e);
            }
        }
    }
    Err(last.expect("the loop ran"))
}

/// The review reason a model-proposed frame carries.
///
/// One function, used both when the plan is first made and when a fresh
/// sidecar with `method = "llm"` is reused on a later `tdy fit` — the
/// acceptance carryover matches on this text, so two wordings would expire
/// every acceptance on the second run.
pub fn llm_frame_reason(spec: &ParseSpec, model: &str) -> String {
    format!(
        "the frame ({}) was proposed by {model} and is checked but not proved unique — \
         confirm it reads the part of the file you mean",
        describe_frame(spec)
    )
}

/// One line saying what a frame does, for the review reason.
fn describe_frame(spec: &ParseSpec) -> String {
    let mut parts = vec![spec.extraction.format_name().to_string()];
    if let Extraction::Json { pointer: Some(p), .. } = &spec.extraction {
        parts.push(format!("pointer {p:?}"));
    }
    if let Extraction::Json { record: true, .. } = &spec.extraction {
        parts.push("record".into());
    }
    if let Extraction::Excel { sheet_name: Some(sh), .. } = &spec.extraction {
        parts.push(format!("sheet {sh:?}"));
    }
    for t in &spec.transforms {
        parts.push(match t {
            Transform::SkipRows { head, tail } => format!("skip_rows {head}+{tail}"),
            Transform::PromoteHeader { rows, .. } => format!("promote_header {rows}"),
            Transform::DropRowsMatching { pattern, .. } => {
                format!("drop_rows_matching {pattern:?}")
            }
            Transform::FillDown { columns, direction } => match direction {
                crate::spec::FillDirection::Down => format!("fill_down {columns:?}"),
                crate::spec::FillDirection::Up => format!("fill_up {columns:?}"),
            },
            Transform::Transpose {} => "transpose".into(),
            Transform::RemoveEmpty {} => "remove_empty".into(),
            Transform::SourceName { name, from, .. } => {
                format!("source_name {name:?} from {from:?}")
            }
            Transform::SectionLabels { column, into, .. } => {
                format!("section_labels {column:?} -> {into:?}")
            }
            Transform::SplitColumn { source, into, .. } => {
                format!("split_column {source:?} -> {into:?}")
            }
            Transform::Unpivot { .. } => "unpivot".into(),
            Transform::Constant { name, .. } => format!("constant {name:?}"),
        });
    }
    parts.join(", ")
}

/// How much of the gate to run.
#[derive(Clone, Copy, PartialEq)]
enum Rigour {
    /// Everything, including the whole-file type verification the target's
    /// `verify` mode asks for.
    Full,
    /// Conformance and the bounded dry run only. Used while *eliminating*
    /// candidate frames, where most candidates exist to be rejected and the
    /// full verification is paid once, by the survivor.
    Gates,
}

/// Try the declared table against every candidate frame the file holds.
///
/// The outcomes and what each means:
/// * exactly one candidate fits — proved by elimination. The note says so and
///   nothing needs review: given the declaration, no other reading exists.
/// * several fit — refused. Two frames that both produce the declared columns
///   are two different answers, and ranking them would be a guess with a
///   plausible wrong number at the end of it.
/// * none fit — the error of the frame that bound the most declared columns,
///   ties going to the sniffer's own frame (`ranked`).
fn fit_by_elimination(
    path: &Path,
    target: &Target,
    limits: Limits,
    fc: FrameCandidates,
) -> Result<Fitted, FitError> {
    let mut survivors: Vec<&(String, ParseSpec)> = Vec::new();
    let mut errors: Vec<(usize, FitError)> = Vec::new();
    for (i, cand) in fc.candidates.iter().enumerate() {
        match fit_framed(path, target, limits, cand.1.clone(), Rigour::Gates) {
            Ok(_) => survivors.push(cand),
            Err(e) => errors.push((i, e)),
        }
    }

    match survivors.as_slice() {
        // The representative failure is the frame that bound the most
        // declared columns — its gaps are the real ones (an API dump's
        // `amount` cannot parse "x"; a record's pointer lands on a string),
        // where a frame that binds nothing only says "no column binds".
        // Ties go to the sniffer's own frame, then to the earlier one.
        [] => Err(errors
            .into_iter()
            .min_by_key(|(i, e)| (unbound(e), *i != fc.ranked, *i))
            .map(|(_, e)| e)
            .expect("candidates was non-empty")),
        [(label, d)] => {
            let mut fitted = fit_framed(path, target, limits, d.clone(), Rigour::Full)?;
            fitted.notes.push(format!(
                "frame proved by elimination: of {} candidate {}, only {label:?} produces \
                 the declared table",
                fc.total, fc.what
            ));
            fitted.spec.notes.push(
                fitted.notes.last().expect("just pushed").clone(),
            );
            Ok(fitted)
        }
        several => Err(FitError::AmbiguousFrame {
            what: fc.what,
            field: fc.field.into(),
            choices: several.iter().map(|(l, _)| l.clone()).collect(),
        }),
    }
}

/// A position of the file, opened at a pointer (or whole), as one declared
/// column claims it.
type Claim<'a> = (usize, Option<&'a str>);

/// How many declared columns a failed frame could not bind at all: the
/// measure of how far it got. A frame that bound everything and then failed
/// on values (or its own gate) bound all of them; one that could not be read
/// bound none.
fn unbound(e: &FitError) -> usize {
    match e {
        FitError::Gaps(g) => g.iter().filter(|g| matches!(g, Gap::NoCandidate { .. })).count(),
        FitError::Unreadable(_) => usize::MAX,
        FitError::Rejected(_) | FitError::DryRun(_) | FitError::AmbiguousFrame { .. } | FitError::Declared(_) => 0,
    }
}

/// [`unbound`], not counting the declared wide pair.
fn unbound_by_name(e: &FitError, target: &Target) -> usize {
    let wide = |c: &str| target.wide().is_some_and(|w| w.holds(c));
    match e {
        FitError::Gaps(g) => g
            .iter()
            .filter(|g| match g {
                Gap::NoCandidate { column, .. } => !wide(column),
                // The wide pair is satisfied by any row promoted to a
                // header; only a column bound *by name* says the row is one.
                _ => false,
            })
            .count(),
        FitError::Unreadable(_) => usize::MAX,
        FitError::Rejected(_) | FitError::DryRun(_) | FitError::AmbiguousFrame { .. } | FitError::Declared(_) => 0,
    }
}

/// Plan a spec onto `target` given the frame to read the file with.
///
/// Under a declared wide reading the frame is searched for once more. A wide
/// table's header cells are *values* — years, dates — and over a body of
/// numbers the sniffer reads such a row as data ("every column it heads holds
/// the same kind of value it does"): alone in a file it leaves the frame
/// headerless, and under a title block the first row of the body is promoted
/// in its place (`STATE | 2008 | …` on row 8, `AK | 2067.69 | …` taken as the
/// header). So when the sniffer's frame binds nothing, each leading row that
/// *spells a declared column* and holds two or more keys is tried as the
/// header, and one stands only if it is the only one whose whole plan passes:
/// a row of data does not spell `Kanton`.
fn fit_framed(
    path: &Path,
    target: &Target,
    limits: Limits,
    draft: ParseSpec,
    rigour: Rigour,
) -> Result<Fitted, FitError> {
    if !header_searchable(target, &draft) {
        return fit_with_frame(path, target, limits, draft, rigour);
    }
    // Under a declared header height a frame that promotes another number
    // of rows is not the declared reading, whatever it binds: the header is
    // looked for. (The sniffer promotes one row; a model may promote more.)
    let first = if frame_is_declared(target, &draft) {
        match fit_with_frame(path, target, limits, draft.clone(), rigour) {
            Err(e) if header_search_cures(&e) => Some(e),
            other => return other,
        }
    } else {
        None
    };
    let (mut passed, best) = header_search(path, target, limits, &draft, rigour);
    let height = target.header_rows.unwrap_or(1) as usize;
    match passed.len() {
        1 => {
            let (at, _, mut fitted, above) = passed.pop().expect("one");
            let note = if height > 1 {
                format!(
                    "rows {}–{} are read as the header, as the target declares \
                     (header_rows = '{height}'): the declared columns bind by name there, \
                     and in no other leading rows",
                    at + 1,
                    at + height
                )
            } else if target.wide().is_none() {
                format!(
                    "row {} is read as the header: the declared columns bind by name there, \
                     and in no other leading row (the sniffer had framed the table otherwise)",
                    at + 1
                )
            } else if at == 0 {
                "the first row is read as the header: the declared columns bind by name \
                 there, and its other cells are the keys of the declared wide reading \
                 (the sniffer had read it as data)"
                    .to_string()
            } else {
                format!(
                    "row {} is read as the header: the declared columns bind by name there, \
                     its other cells are the keys of the declared wide reading, and no other \
                     leading row reads so (the sniffer had framed the table otherwise)",
                    at + 1
                )
            };
            fitted.notes.push(note.clone());
            fitted.spec.notes.push(note);
            // Title lines hold one cell. A row above the header with more is
            // shaped like data, and this frame does not read it: whether it
            // was data is a person's ruling, as for a run the split drops.
            if above > 0 {
                let reason = format!(
                    "{above} of the {at} row(s) above the header on row {} hold two or more \
                     fields and are not read — accept only if they are not part of this dataset",
                    at + 1
                );
                fitted.review = Some(match fitted.review.take() {
                    Some(r) => format!("{r}; {reason}"),
                    None => reason,
                });
            }
            Ok(fitted)
        }
        0 => match (best, first) {
            // A candidate row got further only if it bound a name the
            // sniffer's frame did not; else the report is that frame's.
            (Some(e), Some(first)) if unbound_by_name(&e, target) >= unbound_by_name(&first, target) => {
                Err(first)
            }
            (Some(e), _) => Err(e),
            (None, Some(first)) => Err(first),
            // A declared header height, and no rows that could be it.
            (None, None) => Err(FitError::Declared(no_declared_header(path, &draft, target, limits))),
        },
        _ => {
            let rows: Vec<String> = passed.iter().map(|(at, ..)| (at + 1).to_string()).collect();
            let why = format!(
                "rows {} each read as {} — the declared columns bind by \
                 name and the plan passes under either — and tdy will not choose\n    \
                 Say which in a sidecar: `skip_rows` up to the header, then `promote_header`.",
                rows.join(" and "),
                if height > 1 {
                    format!("the first of this table's {height} header rows")
                } else {
                    "this table's header".to_string()
                }
            );
            match (target.wide(), target.sections()) {
                (Some(w), _) => Err(FitError::Gaps(vec![Gap::Wide { column: w.key().name.clone(), why }])),
                (None, Some(tc)) => Err(FitError::Gaps(vec![Gap::Sections { column: tc.name.clone(), why }])),
                (None, None) => Err(FitError::Declared(why)),
            }
        }
    }
}

/// Whether the header search applies to this target and frame at all.
fn header_searchable(target: &Target, draft: &ParseSpec) -> bool {
    (target.wide().is_some() || target.sections().is_some() || target.header_rows.is_some())
        && target.names_a_column()
        && matches!(draft.extraction, Extraction::Delimited { .. } | Extraction::Excel { .. })
        && !draft.transforms.iter().any(|t| matches!(t, Transform::Transpose {}))
}

/// Whether `draft` promotes the header height the target declares (any
/// frame, when it declares none).
fn frame_is_declared(target: &Target, draft: &ParseSpec) -> bool {
    match target.header_rows {
        None => true,
        Some(n) => draft
            .transforms
            .iter()
            .any(|t| matches!(t, Transform::PromoteHeader { rows, .. } if *rows == n)),
    }
}

/// Why no rows of the file could be the header the target declares, naming
/// the rows that came nearest.
fn no_declared_header(path: &Path, draft: &ParseSpec, target: &Target, limits: Limits) -> String {
    let n = target.header_rows.unwrap_or(1);
    let found = header_windows(path, draft, target, limits);
    let nearest = match (found.one_row, found.nearest) {
        // The commonest reason: this member's header is one row.
        (Some(at), _) => format!(
            "\n    Row {} alone spells them: this member's header is one row. It is not \
             this dataset's layout; exclude it, or give it a target of its own.",
            at + 1
        ),
        (None, Some((at, names, missing))) => format!(
            "\n    The nearest are rows {}–{}, read as [{}], which {}",
            at + 1,
            at + n as usize,
            quoted(&names, 12),
            if missing.is_empty() {
                "spell them, but hold fewer than two key columns or have no record under them".to_string()
            } else {
                format!(
                    "do not spell: {}",
                    missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ")
                )
            }
        ),
        (None, None) => String::new(),
    };
    format!(
        "the target declares header_rows = '{n}', and no {n} consecutive rows among this \
         file's first {HEADER_SEARCH_ROWS} read as that header: joined top to bottom, the \
         cells of each column must spell the declared columns the file holds{nearest}"
    )
}

/// A failure another header row could cure: nothing binds, or the wide
/// reading found no keys in the header the frame promoted.
fn header_search_cures(e: &FitError) -> bool {
    matches!(e, FitError::Gaps(g)
        if g.iter().all(|g| matches!(g, Gap::NoCandidate { .. } | Gap::Wide { .. } | Gap::Sections { .. })))
}

/// One candidate header row that passed: its 0-based row, the frame, the plan,
/// and how many rows above it hold two or more fields.
type Headed = (usize, ParseSpec, Fitted, usize);


/// Try each leading row that could be a wide table's header
/// ([`header_rows`]) in place of the frame's own: every one whose whole plan
/// passes with a column bound by name, and otherwise the failure that bound
/// the most.
fn header_search(
    path: &Path,
    target: &Target,
    limits: Limits,
    draft: &ParseSpec,
    rigour: Rigour,
) -> (Vec<Headed>, Option<FitError>) {
    // The frame the sniffer chose, as (rows skipped, header promoted).
    let skipped = draft
        .transforms
        .iter()
        .find_map(|t| match t {
            Transform::SkipRows { head, .. } => Some(*head as usize),
            _ => None,
        })
        .unwrap_or(0);
    let height = target.header_rows.unwrap_or(1);
    // The frame's own header row was tried already, when it is of the
    // declared height.
    let own = (promotes_header(draft) && frame_is_declared(target, draft)).then_some(skipped);
    let tail = draft
        .transforms
        .iter()
        .find_map(|t| match t {
            Transform::SkipRows { tail, .. } => Some(*tail),
            _ => None,
        })
        .unwrap_or(0);
    let body: Vec<Transform> = draft
        .transforms
        .iter()
        .filter(|t| !matches!(t, Transform::SkipRows { .. } | Transform::PromoteHeader { .. }))
        .cloned()
        .collect();

    let mut passed: Vec<Headed> = Vec::new();
    // Candidates with no record under them: every check on a value passes
    // where there is no value, so the last rows of a table "fit" as the
    // header of nothing.
    let mut empty: Vec<Headed> = Vec::new();
    let mut best: Option<FitError> = None;
    for (at, above) in header_rows(path, draft, target, limits) {
        if own == Some(at) {
            continue;
        }
        let mut headed = draft.clone();
        // The sniffer's count of the rows above its own header is not this
        // frame's: the note travels with the plan and is shown.
        headed.notes.retain(|n| !sniff::is_skipped_leading_note(n));
        if at > 0 {
            headed.notes.push(format!("skipped {at} leading row(s) before the header"));
        }
        headed.transforms = Vec::new();
        if at > 0 || tail > 0 {
            headed.transforms.push(Transform::SkipRows { head: at as u32, tail });
        }
        headed.transforms.push(Transform::PromoteHeader { rows: height, join: " ".into() });
        headed.transforms.extend(body.iter().cloned());
        match fit_with_frame(path, target, limits, headed.clone(), rigour) {
            // A row promoted to a header satisfies the wide pair by itself
            // (its cells become the keys); what says the row *is* a header is
            // a declared column bound there by name.
            Ok(fitted) if binds_by_name(&fitted.spec, target) => {
                let none = engine::preview(&fitted.spec, path, limits, 200).is_ok_and(|b| b.num_rows() == 0);
                if none { &mut empty } else { &mut passed }.push((at, headed, fitted, above))
            }
            Ok(_) => {}
            Err(e) => {
                let better = |b: &FitError| unbound_by_name(&e, target) < unbound_by_name(b, target);
                if best.as_ref().map(better).unwrap_or(true) {
                    best = Some(e);
                }
            }
        }
    }
    // A file that is only a header is one such candidate, alone, with no
    // row above it that looks like data.
    if passed.is_empty() && best.is_none() && empty.len() == 1 && empty[0].3 == 0 {
        passed = empty;
    }
    (passed, best)
}

/// The frame the header search settles on for `draft`, when the frame as it
/// stands fails in a way the search cures and exactly one row passes. For the
/// region split, which gates and keeps *frames*.
fn searched_frame(path: &Path, target: &Target, limits: Limits, draft: &ParseSpec) -> Option<ParseSpec> {
    if !header_searchable(target, draft) {
        return None;
    }
    if frame_is_declared(target, draft) {
        match fit_with_frame(path, target, limits, draft.clone(), Rigour::Gates) {
            Err(e) if header_search_cures(&e) => {}
            _ => return None,
        }
    }
    let (mut passed, _) = header_search(path, target, limits, draft, Rigour::Gates);
    (passed.len() == 1).then(|| passed.remove(0).1)
}

/// How many leading rows are looked at for a header of values.
const HEADER_SEARCH_ROWS: usize = 64;

/// The leading rows of the file, as extracted, that could be a wide table's
/// header: a declared column outside the wide pair is spelt there, and two or
/// more cells are keys. Under declared section labels (and no wide reading)
/// it is a row that spells every column the file must hold. Indices count
/// extracted rows, as `skip_rows` does.
fn header_rows(path: &Path, draft: &ParseSpec, target: &Target, limits: Limits) -> Vec<(usize, usize)> {
    header_windows(path, draft, target, limits).candidates
}

/// What a search for the header found among a file's leading rows.
struct HeaderWindows {
    /// Each candidate: its 0-based first row, and how many rows above it
    /// hold two or more fields.
    candidates: Vec<(usize, usize)>,
    /// Under a declared height: the rows that spelt the most declared
    /// columns, short of all of them.
    nearest: Option<Nearest>,
    /// Under a declared height: a row that spells every held column alone.
    one_row: Option<usize>,
}

/// The rows a header search came nearest to: the 0-based first row, the
/// column names read there, and the declared columns they do not spell.
type Nearest = (usize, Vec<String>, Vec<String>);

/// [`header_rows`] for the declared header height: each candidate is the
/// first of `header_rows` rows, read as `promote_header` reads them — and,
/// for a refusal, the rows that spelt the most declared columns.
fn header_windows(
    path: &Path,
    draft: &ParseSpec,
    target: &Target,
    limits: Limits,
) -> HeaderWindows {
    let height = target.header_rows.unwrap_or(1) as usize;
    let opts = ExtractOpts::capped(limits, HEADER_SEARCH_ROWS + height);
    let Ok(table) = engine::extract(&draft.extraction, path, &opts) else {
        return HeaderWindows { candidates: Vec::new(), nearest: None, one_row: None };
    };
    let filled = |row: &Vec<String>| row.iter().filter(|c| !c.trim().is_empty()).count();
    let wide = target.wide();
    // The columns the file must hold by name: all but the wide reading's, the
    // label column, a column read from the member's name and a declared
    // null fill.
    let held: Vec<&crate::target::TargetColumn> = target
        .columns
        .iter()
        .filter(|tc| {
            tc.sections.is_none()
                && tc.source.is_none()
                && !tc.if_missing_null
                && !wide.as_ref().is_some_and(|w| w.holds(&tc.name))
        })
        .collect();
    let mut above = 0usize;
    let mut out = Vec::new();
    let mut nearest: Option<(usize, Nearest)> = None;
    let mut one_row: Option<usize> = None;
    for (i, row) in table.rows.iter().take(HEADER_SEARCH_ROWS).enumerate() {
        if height > 1
            && one_row.is_none()
            && !held.is_empty()
            && held.iter().all(|tc| !bind(tc, row, target.match_mode).is_empty())
        {
            one_row = Some(i);
        }
        // The header as it would be promoted from here: one row as it
        // stands, several joined as `promote_header` joins them. A blank row
        // is no row of a header.
        let window = table.rows.get(i..i + height).filter(|w| w.iter().all(|r| filled(r) > 0));
        let read = window.map(|w| {
            if height == 1 {
                (row.clone(), None)
            } else {
                let (_, origin, levels) = engine::promote_header_levels(w.to_vec(), " ");
                (origin, Some(levels))
            }
        });
        let is_header = read.is_some_and(|(names, levels)| {
            let named = |tc: &crate::target::TargetColumn| !bind(tc, &names, target.match_mode).is_empty();
            // How many columns hold something in the header: a title line
            // spelling one declared column is no header.
            let columns = match &levels {
                Some(l) => (0..names.len()).filter(|at| l.column(*at).iter().any(|c| !c.is_empty())).count(),
                None => filled(&names),
            };
            let all_held = !held.is_empty() && columns >= 2 && held.iter().all(|tc| named(tc));
            if height > 1 {
                let spelt = held.iter().filter(|tc| named(tc)).count();
                if nearest.as_ref().is_none_or(|(best, _)| spelt > *best) && spelt > 0 {
                    let missing = held.iter().filter(|tc| !named(tc)).map(|tc| tc.name.clone()).collect();
                    nearest = Some((spelt, (i, names.clone(), missing)));
                }
            }
            match &wide {
                Some(w) => {
                    let keys = match (&levels, w.by_row()) {
                        (Some(l), true) => (0..names.len())
                            .filter(|at| {
                                let cells = l.column(*at);
                                !names[*at].trim().is_empty() && row_keys_accept(w, &cells, target)
                            })
                            .count(),
                        _ => names
                            .iter()
                            .filter(|c| !c.trim().is_empty() && key_candidate(w.key(), c, target))
                            .count(),
                    };
                    // Under a declared height every held column is spelt in
                    // the header; else one is enough to say the row is one.
                    let by_name = if height > 1 {
                        all_held || held.is_empty()
                    } else {
                        target.columns.iter().any(|tc| !w.holds(&tc.name) && named(tc))
                    };
                    by_name && keys >= 2
                }
                // No wide reading: a header is a row that spells every
                // column the file must hold. Two at least, or a title line
                // spelling one would do.
                None => all_held,
            }
        });
        if is_header {
            out.push((i, above));
        }
        if filled(row) >= 2 {
            above += 1;
        }
    }
    HeaderWindows { candidates: out, nearest: nearest.map(|(_, n)| n), one_row }
}

/// Under keys declared by header row (`row = 'k'`): do the rows that say
/// which columns are keys — the typed ones and the ones that list their
/// `keys` — all accept this column's header cells? `cells` is the column's
/// cell in each header row, top first.
fn row_keys_accept(wide: &crate::target::WideDecl<'_>, cells: &[&str], target: &Target) -> bool {
    wide.keys.iter().filter(|k| key_decides(k)).all(|k| {
        let cell = k.header_row.and_then(|r| cells.get(r as usize - 1)).copied().unwrap_or("");
        !cell.trim().is_empty() && key_candidate(k, cell, target)
    })
}

/// Whether a key column says which header cells are keys: a typed one does
/// (a cell reads as a year or it does not), and so does one that lists them.
/// Any cell reads as text.
fn key_decides(key: &crate::target::TargetColumn) -> bool {
    !matches!(key.dtype, ArrowType::Utf8) || !key.keys.is_empty()
}

/// Does a column other than the declared wide pair read a column of the file?
fn binds_by_name(spec: &ParseSpec, target: &Target) -> bool {
    let Some(wide) = target.wide() else { return true };
    spec.columns.iter().any(|c| {
        !wide.holds(&c.name)
            && !spec.transforms.iter().any(|t| {
                matches!(t, Transform::Constant { name, .. } | Transform::SourceName { name, .. } | Transform::SectionLabels { into: name, .. } if name == c.source_name())
            })
    })
}

/// [`fit_framed`], for exactly the frame given.
/// What every note about lines cut as notes under the table begins with, so
/// the pile report can show it.
pub const NOTES_UNDER: &str = "notes under the table: ";

/// The longest trailing run of one-cell rows that is looked at as notes. A
/// longer one is a sparse table, not a legend.
const NOTES_UNDER_MAX: usize = 256;

/// Fit one frame; and when its only failures are values that do not type,
/// try it once more without the notes that sit directly under the table.
///
/// Official statistics end a table with its sources and footnotes in the
/// first column, no blank row between, so the split has nothing to split at
/// and each note is a value that cannot be a percentile. The cut is narrow
/// on purpose: only a run of rows that reaches the end of the table, each
/// holding exactly one cell under a table of two columns or more, and it
/// begins at the first of them that the plan cannot read — the smallest cut
/// under which the whole plan passes. A last row holding only a key that
/// does read stays data. Nothing is cut from a frame that fits as it
/// stands, so a note under a TEXT column is still read as a row.
fn fit_with_frame(
    path: &Path,
    target: &Target,
    limits: Limits,
    draft: ParseSpec,
    rigour: Rigour,
) -> Result<Fitted, FitError> {
    let first = match fit_one_frame(path, target, limits, draft.clone(), rigour) {
        Err(FitError::Gaps(g)) if g.iter().all(|g| matches!(g, Gap::Untypable { .. })) => FitError::Gaps(g),
        Ok(mut fitted) => {
            if rigour == Rigour::Full {
                note_rows_read_as_data(path, limits, &mut fitted);
            }
            return Ok(fitted);
        }
        other => return other,
    };
    let Some(run) = trailing_one_cell_rows(path, &draft, limits).map(|t| t.cells) else {
        return Err(first);
    };
    let cut = |k: usize| fit_one_frame(path, target, limits, with_tail(&draft, k as u32), rigour);
    let Ok(mut fitted) = cut(run.len()) else {
        return Err(first);
    };
    // Cutting more can only remove failures, so the smallest passing cut is
    // found by halving; the row it begins at is one the plan could not read.
    let (mut lo, mut hi) = (1, run.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        match cut(mid) {
            Ok(f) => {
                fitted = f;
                hi = mid;
            }
            Err(_) => lo = mid + 1,
        }
    }
    let note = format!(
        "{NOTES_UNDER}the last {hi} row(s) hold one cell each, and the first of them (\"{}\") \
         is in a row the plan cannot read — they are not read",
        run[run.len() - hi]
    );
    fitted.notes.push(note.clone());
    fitted.spec.notes.push(note);
    if rigour == Rigour::Full {
        note_rows_read_as_data(path, limits, &mut fitted);
    }
    Ok(fitted)
}

/// What the note about one-cell rows at the end of a table that *are* read
/// begins with, so the pile report can show it.
pub const ONE_CELL_ROWS_READ: &str = "one-cell rows at the end are read as data: ";

/// Say so when a plan that passed reads a trailing run of one-cell rows as
/// records — the case [`fit_with_frame`]'s cut never sees, because nothing
/// failed: a source line under a TEXT column is a value of that column, with
/// NULL beside it.
///
/// A note, never a cut: the rows read, and nothing proves they are not data.
/// It is held to the shape a legend has. Every cell of the run sits in a
/// column the plan reads as text or does not read at all (a cell that reads
/// as a date or a number is a key with its values missing), and no row above
/// the run holds one cell only (where the table itself has such rows, a
/// label with nothing beside it is ordinary there). The rows a
/// `section_labels` step takes are labels, not rows of the table, and are
/// not counted as such rows. Under an `unpivot`, a cell in an unpivoted
/// column is read as the value column reads it.
fn note_rows_read_as_data(path: &Path, limits: Limits, fitted: &mut Fitted) {
    let spec = &fitted.spec;
    let Some(run) = trailing_one_cell_rows(path, spec, limits) else { return };
    if run.interior > 0 {
        return;
    }
    let unpivot = spec.transforms.iter().find_map(|t| match t {
        Transform::Unpivot { value_columns, value_name, .. } => Some((value_columns, value_name)),
        _ => None,
    });
    let reads_as_text = |at: &usize| {
        let Some(name) = run.header.get(*at) else { return false };
        // The plan's column that reads this cell: the unpivot's value
        // column for a cell under an unpivoted header, else the one bound
        // to the file's column.
        let read_as = match unpivot {
            Some((values, value)) if values.contains(name) => value,
            _ => name,
        };
        spec.columns
            .iter()
            .filter(|c| c.source_name() == read_as)
            .all(|c| matches!(c.dtype, DType::Utf8))
    };
    if !run.at.iter().all(reads_as_text) {
        return;
    }
    let n = run.cells.len();
    let note = format!(
        "{ONE_CELL_ROWS_READ}the last {n} row(s) hold one cell each (the first: \"{}\") and each \
         is a record with NULL beside it — if they are footnotes, cut them with \
         skip_rows (tail = {n}) in the member's sidecar; declaring NOT NULL a number or \
         date column they leave empty cuts them too",
        run.cells[0]
    );
    fitted.notes.push(note.clone());
    fitted.spec.notes.push(note);
}

/// `draft` with `k` more rows cut from the end of the table.
fn with_tail(draft: &ParseSpec, k: u32) -> ParseSpec {
    let mut spec = draft.clone();
    match spec.transforms.iter_mut().find_map(|t| match t {
        Transform::SkipRows { tail, .. } => Some(tail),
        _ => None,
    }) {
        Some(tail) => *tail += k,
        None => spec.transforms.insert(0, Transform::SkipRows { head: 0, tail: k }),
    }
    spec
}

/// The run of one-cell rows that ends a framed table.
struct TrailingRun {
    /// The one filled cell of each row, top to bottom, shortened for a message.
    cells: Vec<String>,
    /// The column each of those cells sits in.
    at: Vec<usize>,
    /// The framed table's header, which `at` indexes.
    header: Vec<String>,
    /// One-cell rows above the run, under the table's first fuller row.
    interior: usize,
}

/// The run of one-cell rows that ends the framed table. `None` when the
/// table does not end in such a run, has a single column, is nothing but the
/// run, or the run is longer than [`NOTES_UNDER_MAX`].
fn trailing_one_cell_rows(path: &Path, draft: &ParseSpec, limits: Limits) -> Option<TrailingRun> {
    if !matches!(draft.extraction, Extraction::Delimited { .. } | Extraction::Excel { .. })
        || draft.transforms.iter().any(|t| matches!(t, Transform::Transpose {}))
    {
        return None;
    }
    struct Run {
        cells: std::collections::VecDeque<(usize, String)>,
        len: usize,
        above: bool,
        wide: bool,
        interior: usize,
        header: Vec<String>,
        /// The plan reads a column untrimmed (`keep_whitespace`), so a cell
        /// of only whitespace may be a value: such a row is not counted as
        /// holding one cell. Which column it is in is not asked — erring
        /// towards saying nothing about rows the plan may read in full.
        keep_ws: bool,
        /// The plan's `section_labels` step: its column and pattern. A row
        /// it takes as a label is no row of the table.
        label: Option<(String, Option<regex::Regex>)>,
        label_at: Option<usize>,
    }
    impl Run {
        fn headed(&mut self, header: &[String]) {
            self.wide |= header.len() >= 2;
            self.header = header.to_vec();
            self.label_at = self.label.as_ref().and_then(|(c, _)| header.iter().position(|h| h == c));
        }
        fn see(&mut self, row: &[String]) {
            self.wide |= row.len() >= 2;
            let is_label = match (&self.label, self.label_at) {
                (Some((_, re)), Some(at)) => engine::section_label(row, at, re.as_ref()).is_some(),
                _ => false,
            };
            if is_label {
                if self.above {
                    self.interior += self.len;
                }
                self.above = true;
                self.len = 0;
                self.cells.clear();
                return;
            }
            let keep_ws = self.keep_ws;
            let mut filled = row
                .iter()
                .enumerate()
                .filter(|(_, c)| if keep_ws { !c.is_empty() } else { !c.trim().is_empty() });
            match (filled.next(), filled.next()) {
                (Some((at, only)), None) => {
                    self.len += 1;
                    if self.cells.len() == NOTES_UNDER_MAX {
                        self.cells.pop_front();
                    }
                    let short: String = only.trim().chars().take(60).collect();
                    self.cells.push_back((at, short));
                }
                _ => {
                    if self.above {
                        self.interior += self.len;
                    }
                    self.above = true;
                    self.len = 0;
                    self.cells.clear();
                }
            }
        }
    }
    impl crate::stream::FramedSink for Run {
        fn header(&mut self, header: &[String], _: &[String]) -> Result<()> {
            self.headed(header);
            Ok(())
        }
        fn row(&mut self, row: &[String]) -> Result<bool> {
            self.see(row);
            Ok(true)
        }
    }
    let mut run = Run {
        cells: Default::default(),
        len: 0,
        above: false,
        wide: false,
        interior: 0,
        header: Vec::new(),
        keep_ws: draft.columns.iter().any(|c| c.parse.keep_whitespace),
        label: draft.transforms.iter().find_map(|t| match t {
            Transform::SectionLabels { column, pattern, .. } => {
                Some((column.clone(), pattern.as_deref().and_then(|p| regex::Regex::new(p).ok())))
            }
            _ => None,
        }),
        label_at: None,
    };
    let framing = crate::profile::framing_of(draft);
    if crate::stream::enabled() && crate::stream::can_stream(&framing) {
        crate::stream::framed_rows(&framing, path, limits, &mut run).ok()?;
    } else {
        // Without the blank-row drop: `skip_rows` counts the rows a sheet
        // has, blank ones included, and a blank row ends the run.
        let mut table = engine::extract(&framing.extraction, path, &ExtractOpts::full(limits)).ok()?;
        engine::apply_transforms(&mut table, &framing.transforms).ok()?;
        table.ensure_header().ok()?;
        run.headed(&table.header.take().unwrap_or_default());
        for row in &table.rows {
            run.see(row);
        }
    }
    (run.wide && run.above && run.len > 0 && run.len <= NOTES_UNDER_MAX).then(|| {
        let (at, cells) = run.cells.into_iter().unzip();
        TrailingRun { cells, at, header: run.header, interior: run.interior }
    })
}

fn fit_one_frame(
    path: &Path,
    target: &Target,
    limits: Limits,
    draft: ParseSpec,
    rigour: Rigour,
) -> Result<Fitted, FitError> {
    // 2. The probe: the same table the executor will see, capped.
    let mut draft = draft;
    let mut first = probe(path, &draft, limits).map_err(FitError::Unreadable)?;
    // A declared `section_labels` column the file does not hold: the rows
    // that hold only their first cell are its values. One step on the frame,
    // made before anything is bound, so every other column is bound and
    // typed over the rows that are left.
    let mut section_notes: Vec<String> = Vec::new();
    let mut section_gap: Option<Gap> = None;
    if let Some(tc) = target.sections() {
        let lacks = bind(tc, &first.origin, target.match_mode).is_empty();
        let made = draft.transforms.iter().any(|t| matches!(t, Transform::SectionLabels { .. }));
        if lacks && !made {
            match sectioned(path, &draft, tc, limits) {
                Ok(Some((with, notes))) => {
                    first = probe(path, &with, limits).map_err(FitError::Unreadable)?;
                    draft = with;
                    section_notes = notes;
                }
                Ok(None) => {}
                Err(g) => section_gap = Some(g),
            }
        }
    }
    let Probe { header, origin, rows, levels } = first;

    // 3. Bind and type, collecting every gap rather than stopping at the
    //    first — a user fixing a twelve-file dataset wants the whole list.
    let mut columns = Vec::with_capacity(target.columns.len());
    let mut gaps = Vec::new();
    // Which declared column claimed each position of the file, so a second
    // claim on the same position is caught rather than duplicated. A
    // position opened at two different `pointer`s is two values, not one
    // claimed twice: `games` holds the sell price and the buy price.
    let mut claimed: std::collections::HashMap<Claim<'_>, String> = std::collections::HashMap::new();
    // Declared-absent columns to fill with nulls, as `constant` transforms.
    let mut null_fills: Vec<String> = Vec::new();
    // The framing's own notes travel with the plan. The sniffer's auto-drop of
    // a repeated header row is recorded there, and a fitted spec that quietly
    // removes rows without saying so is exactly the kind of silence this
    // project is built against.
    let mut notes: Vec<String> = draft
        .notes
        .iter()
        .filter(|n| {
            n.starts_with(sniff::DROPPED_NOTE)
                || n.starts_with(sniff::ENCODING_GUESSED)
                || n.starts_with(sniff::ENCODING_DECLARED)
                || n.as_str() == sniff::SUMMARY_ROW_DROPPED
                || sniff::is_skipped_leading_note(n)
        })
        .cloned()
        .collect();
    // A plan made under a declared `format` says so, which is how a changed
    // or retracted declaration is seen in a plan that still conforms.
    if let (Some(f), false) = (target.format, matches!(draft.extraction, Extraction::Excel { .. })) {
        notes.push(format!("{}{}", sniff::FORMAT_DECLARED, f.label()));
    }
    notes.append(&mut section_notes);
    // Declared columns that are this file's *values*, judged once over every
    // unbound column so the diagnosis is the same for each of them.
    let unbound: Vec<&crate::target::TargetColumn> = target
        .columns
        .iter()
        .filter(|tc| tc.source.is_none() && bind(tc, &origin, target.match_mode).is_empty())
        .collect();
    let long_form = long_form_holders(&unbound, &origin, &rows, target.match_mode);
    // The declared wide reading, tried only for a member that has neither of
    // its two columns by name and whose frame found a header to read keys
    // from. One shape step, after the file as it stands left both unbound.
    let table = Probe { header: header.clone(), origin: origin.clone(), rows, levels };
    let Probe { rows, .. } = &table;
    let mut wide = if promotes_header(&draft) { plan_wide(target, &table) } else { None };
    // Header cells no declared column claims, for the undeclared-wide hint.
    let unclaimed = unclaimed_cells(target, &origin);

    // Columns read from the member's name, as `source_name` transforms.
    let mut from_name: Vec<Transform> = Vec::new();
    for tc in &target.columns {
        if tc.sections.is_some() {
            if let Some(g) = section_gap.take() {
                gaps.push(g);
                continue;
            }
        }
        if let Some(src) = &tc.source {
            match named_column(tc, src, path, &draft.extraction, &header, target) {
                Ok((column, note)) => {
                    from_name.push(Transform::SourceName {
                        name: tc.name.clone(),
                        from: src.part,
                        pattern: src.pattern.clone(),
                    });
                    notes.push(note);
                    columns.push(column);
                }
                Err(g) => gaps.push(g),
            }
            continue;
        }
        match (&mut wide, tc.from) {
            (Some(Ok(w)), Some(part)) => {
                columns.push(match part {
                    Wide::Header => w
                        .keys
                        .iter()
                        .find(|k| k.name == tc.name)
                        .cloned()
                        .expect("a key column of the plan per from = 'header' column"),
                    Wide::Cells => w.value.clone(),
                });
                // The reading's notes once, with its first key column.
                if part == Wide::Header {
                    notes.append(&mut w.notes);
                }
                continue;
            }
            (Some(Err(g)), Some(_)) => {
                gaps.append(g);
                continue;
            }
            _ => {}
        }
        // Matching is done against the *file's* spelling, so two columns the
        // file calls `Betrag` are two candidates rather than one — the dedupe
        // that renames the second to `Betrag_2` exists so a spec can address
        // it, not so a planner can pretend the collision did not happen.
        let candidates = bind(tc, &origin, target.match_mode);
        let source = match candidates.len() {
            0 if tc.if_missing_null => {
                // Declared absent: the target says a file without this column
                // still fits, null-filled. The declaration is the
                // authorisation — it sits in the reviewed `.tdy.sql`, so the
                // planner is executing a decision, not making one — which is
                // why this carries a note but no review reason.
                null_fills.push(tc.name.clone());
                notes.push(format!(
                    "`{}`: no column of this file supplies it; filled with NULL as the \
                     target declares (if_missing = 'null')",
                    tc.name
                ));
                columns.push(ColumnSpec {
                    name: tc.name.clone(),
                    source: None,
                    dtype: null_fill_dtype(&tc.dtype),
                    nullable: tc.nullable,
                    parse: ValueParsing::default(),
                    pointer: None,
                });
                continue;
            }
            0 => {
                gaps.push(Gap::NoCandidate {
                    column: tc.name.clone(),
                    want: render(&tc.dtype),
                    tried: std::iter::once(tc.name.clone())
                        .chain(tc.matches.iter().cloned())
                        .collect(),
                    header: origin.clone(),
                    long_form: long_form.get(&tc.name).cloned().map(String::into_boxed_str),
                    wide: (target.wide().is_none() && promotes_header(&draft))
                        .then(|| reads_as(tc, &unclaimed, target))
                        .filter(|w| !w.is_empty())
                        .map(Box::new),
                });
                continue;
            }
            // Exactly one candidate: translate the file's spelling back to
            // the addressable name at the same position.
            1 => {
                let at = candidates[0].0;
                header.get(at).cloned().unwrap_or_else(|| candidates[0].1.clone())
            }
            _ => {
                gaps.push(Gap::Ambiguous {
                    column: tc.name.clone(),
                    candidates: candidates.clone(),
                });
                continue;
            }
        };

        let idx = header.iter().position(|h| *h == source).expect("bound to a real header cell");
        let claim = (idx, tc.pointer.as_deref());
        if let Some(other) = claimed.get(&claim) {
            gaps.push(Gap::Collides {
                column: tc.name.clone(),
                other: other.clone(),
                source: source.clone(),
            });
            continue;
        }
        claimed.insert(claim, tc.name.clone());
        let raw: Vec<&str> =
            rows.iter().map(|r| r.get(idx).map(|s| s.as_str()).unwrap_or("")).collect();
        // A declared pointer: the candidates are the pointed-at values, and
        // those are what is type-checked — never the JSON text around them.
        let pointed = match pointed_values(tc, &draft.extraction, &raw) {
            Ok(p) => p,
            Err(why) => {
                gaps.push(Gap::Untypable {
                    column: tc.name.clone(),
                    source: source.clone(),
                    want: render(&tc.dtype),
                    why,
                });
                continue;
            }
        };
        // Nothing at the pointer is a null, so a NOT NULL column refuses the
        // member — said in the pointer's terms, naming the row, rather than
        // as a type failure on an empty string.
        if let (Some(p), false, Some(ptr)) = (&pointed, tc.nullable, &tc.pointer) {
            if let Some(i) = p.iter().position(|v| v.trim().is_empty()) {
                gaps.push(Gap::NothingAtPointer {
                    column: tc.name.clone(),
                    source: source.clone(),
                    pointer: ptr.clone(),
                    want: render(&tc.dtype),
                    row: i + 1,
                });
                continue;
            }
        }
        let values: Vec<&str> = match &pointed {
            Some(p) => p.iter().map(String::as_str).collect(),
            None => raw,
        };

        match type_for(
            &Want { column: &tc.name, source: &source, dtype: &tc.dtype, nullable: tc.nullable, round: tc.round, year_pivot: tc.year_pivot, epoch: tc.epoch, na: &tc.na_values, keep_ws: tc.keep_whitespace, formats: &tc.formats },
            &values,
            target.date_order,
            target.decimal_separator,
        ) {
            Ok((dtype, parse, note)) => {
                if let Some(n) = note {
                    notes.push(n);
                }
                notes.push(binding_note(&tc.name, &source));
                // A declared missing-value token the file does hold: the
                // declaration authorises the NULL, and the plan says it took it.
                let seen: Vec<&String> = tc
                    .na_values
                    .iter()
                    .filter(|n| values.iter().any(|v| v.trim().eq_ignore_ascii_case(n)))
                    .collect();
                if !seen.is_empty() {
                    notes.push(format!(
                        "`{}`: {} read as NULL, as the target declares (na_values)",
                        tc.name,
                        seen.iter().map(|n| format!("{n:?}")).collect::<Vec<_>>().join(", ")
                    ));
                }
                columns.push(ColumnSpec {
                    name: tc.name.clone(),
                    source: Some(source),
                    dtype,
                    nullable: tc.nullable,
                    parse,
                    pointer: tc.pointer.clone(),
                });
            }
            Err(g) => gaps.push(g),
        }
    }

    // A file has one header, so the hint that an unbound column may *be* it
    // goes on one column: the first whose type is a key's (a count, a date)
    // rather than a measure's — `2021` reads as a DECIMAL too.
    let hinted: Vec<usize> = gaps
        .iter()
        .enumerate()
        .filter(|(_, g)| matches!(g, Gap::NoCandidate { wide: Some(_), .. }))
        .map(|(i, _)| i)
        .collect();
    if hinted.len() > 1 {
        let keyish = |g: &Gap| {
            target.columns.iter().find(|tc| tc.name == g.column()).is_some_and(|tc| {
                !matches!(tc.dtype, ArrowType::Decimal128(..) | ArrowType::Float64)
            })
        };
        let keep = hinted.iter().copied().find(|&i| keyish(&gaps[i])).unwrap_or(hinted[0]);
        for i in hinted.into_iter().filter(|&i| i != keep) {
            if let Gap::NoCandidate { wide, .. } = &mut gaps[i] {
                *wide = None;
            }
        }
    }

    // Where the section reading itself failed, the label rows are still in
    // the table, and a value column refused for the empty cells beside a
    // label is a consequence, not a second problem.
    if gaps.iter().any(|g| matches!(g, Gap::Sections { .. })) {
        gaps.retain(|g| !matches!(g, Gap::Untypable { .. }));
    }
    if !gaps.is_empty() {
        return Err(FitError::Gaps(gaps));
    }

    let mut transforms = draft.transforms;
    if let Some(Ok(w)) = &wide {
        // Every bound column is carried through: unpivot's output is its id
        // columns, then the key, then the value, and nothing else.
        let mut id_columns: Vec<String> = Vec::new();
        let made = |c: &ColumnSpec| c.name == w.value.name || w.keys.iter().any(|k| k.name == c.name);
        for c in columns.iter().filter(|c| !made(c)) {
            if let Some(s) = &c.source {
                if !id_columns.contains(s) {
                    id_columns.push(s.clone());
                }
            }
        }
        transforms.push(Transform::Unpivot {
            id_columns,
            value_columns: w.value_columns.clone(),
            variable_name: w.variable.clone(),
            value_name: w.value.name.clone(),
            levels: w.levels.clone(),
        });
    }
    // After every structural transform, so the header the constants extend is
    // the final one.
    transforms.extend(
        null_fills
            .iter()
            .map(|n| Transform::Constant { name: n.clone(), value: String::new() }),
    );
    transforms.extend(from_name);
    let spec = ParseSpec {
        extraction: draft.extraction,
        transforms,
        columns,
        // A fitted spec is not a guess, so it carries no confidence: it either
        // passed every gate or it does not exist.
        confidence: None,
        notes: notes.clone(),
    };

    // 4. The gate. `conforms` proves the shape without I/O; the dry run proves
    //    the values parse. Both, in that order, because the cheap total proof
    //    should reject before the expensive partial one runs.
    if let Err(m) = conforms(&spec, target) {
        return Err(FitError::Rejected(m));
    }
    engine::dry_run(&spec, path, limits)
        .map_err(FitError::DryRun)?;

    // `verify = 'full'` (the default) is the whole reason a target is worth
    // declaring: `dry_run` reads a bounded prefix, and the four fixtures in
    // `testdata/late_surprise_*` exist because the prefix lies — a column that
    // is an integer for forty thousand rows and then `NA`. Proving the type on
    // every row is what turns "the plan looked right" into "the plan is
    // right". `verify = 'head'` opts out, for datasets where that read is too
    // expensive to pay on every fit.
    if rigour == Rigour::Full && target.verify == Verify::Full {
        if let Ok(v) = crate::stream::verify(&spec, path, limits, &[]) {
            let mut late = Vec::new();
            for (i, why) in &v.failing {
                let Some(c) = spec.columns.get(*i) else { continue };
                let Some(tc) = target.columns.iter().find(|t| t.name == c.name) else { continue };
                let detail = match v.offenders.iter().find(|o| o.column == *i) {
                    Some(o) => {
                        let n = if o.capped {
                            format!("at least {}", o.count)
                        } else {
                            o.count.to_string()
                        };
                        let shown: Vec<String> = o
                            .examples
                            .iter()
                            .map(|(row, val)| format!("{val:?} (row {row})"))
                            .collect();
                        format!(
                            "{n} of {} value(s) do not parse, past the sample: {}",
                            v.rows,
                            shown.join(", ")
                        )
                    }
                    None => why.clone(),
                };
                late.push(Gap::Untypable {
                    column: c.name.clone(),
                    source: c.source_name().to_string(),
                    want: render(&tc.dtype),
                    why: detail,
                });
            }
            if !late.is_empty() {
                return Err(FitError::Gaps(late));
            }
        }
    }

    let review = {
        let rs = review_reasons_for(&spec, target);
        (!rs.is_empty()).then(|| rs.join("; "))
    };
    Ok(Fitted { spec, notes, review })
}

/// What the note about a column read from section labels holds, after the
/// column, so the pile report can show it.
pub const SECTION_LABELS: &str = " are read as section labels, as the target declares";

/// `draft` with the step that reads the file's section labels into `tc`,
/// and the notes that say what was read: `None` when no row of the framed
/// table holds only its first cell (the file has no sections, and the column
/// is a gap or a declared null fill like any other the file lacks).
///
/// The whole framed table is read once, by the executor's own extraction and
/// its own label test, to say three things a capped probe cannot: which
/// labels there are (the note lists them, since a declaration authorises the
/// reading and a person can still see what it took), whether two stand with
/// no record between them (sections inside sections — a gap), and whether
/// the table ends in such rows with no record under them. Those are not
/// labels, having nothing to label: they are cut as notes under the table
/// are, with a note quoting the first.
fn sectioned(
    path: &Path,
    draft: &ParseSpec,
    tc: &crate::target::TargetColumn,
    limits: Limits,
) -> Result<Option<(ParseSpec, Vec<String>)>, Gap> {
    if !matches!(draft.extraction, Extraction::Delimited { .. } | Extraction::Excel { .. })
        || draft.transforms.iter().any(|t| matches!(t, Transform::Transpose {} | Transform::Unpivot { .. }))
    {
        return Ok(None);
    }
    let declared = tc.sections.as_ref().expect("a section_labels column");
    let gap = |why: String| Gap::Sections { column: tc.name.clone(), why };
    let re = match &declared.pattern {
        Some(p) => Some(engine::compile(p, "section_labels").map_err(|e| gap(e.to_string()))?),
        None => None,
    };
    // The framed table, blank rows kept: `skip_rows` counts the rows a sheet
    // has, and the cut below is written as a `skip_rows` tail.
    let framing = crate::profile::framing_of(draft);
    let Ok(mut table) = engine::extract(&framing.extraction, path, &ExtractOpts::full(limits)) else {
        return Ok(None);
    };
    if engine::apply_transforms(&mut table, &framing.transforms).is_err() || table.ensure_header().is_err() {
        return Ok(None);
    }
    let header = table.header.clone().unwrap_or_default();
    if header.len() < 2 {
        return Ok(None);
    }
    // A member the target lets go without the column is not refused for
    // having no sections: the column is null-filled, as declared.
    let none = || {
        if tc.if_missing_null {
            return Ok(None);
        }
        Err(gap(format!(
            "no row under the header holds only `{}`{}, so nothing in this file is a section \
             label. If the file has the column under another name, add it to `matches`",
            header[0],
            if re.is_some() { " and matches the declared pattern" } else { "" }
        )))
    };
    let blank = |r: &[String]| r.iter().all(|c| c.trim().is_empty());
    let label = |r: &[String]| engine::section_label(r, 0, re.as_ref());
    // Rows after the last record: labels with nothing under them.
    let last_record = table.rows.iter().rposition(|r| !blank(r) && label(r).is_none());
    let Some(last_record) = last_record else { return none() };
    let tail = &table.rows[last_record + 1..];
    let cut: Vec<&String> = tail.iter().filter(|r| !blank(r)).map(|r| &r[0]).collect();
    let cut_rows = if cut.is_empty() { 0 } else { tail.len() };

    let mut labels: Vec<String> = Vec::new();
    let mut above = 0usize;
    let mut open: Option<(usize, String)> = None;
    for (i, row) in table.rows[..=last_record].iter().enumerate() {
        if blank(row) {
            continue;
        }
        match label(row) {
            Some(l) => {
                if let Some((at, first)) = &open {
                    return Err(gap(format!(
                        "rows {} ({first:?}) and {} ({l:?}) under the header both hold only \
                         `{}`, with no record between them — sections inside sections are not \
                         read into one column. If one of the two is not a label, declare a \
                         pattern only the labels match",
                        at + 1,
                        i + 1,
                        header[0]
                    )));
                }
                open = Some((i, l.clone()));
                labels.push(l);
            }
            None => {
                open = None;
                if labels.is_empty() {
                    above += 1;
                }
            }
        }
    }
    if labels.is_empty() {
        return none();
    }
    // Rows above the first label are in no section. A NOT NULL column cannot
    // hold them, and said here it names the rows rather than an empty cell.
    if above > 0 && !tc.nullable {
        return Err(gap(format!(
            "the {above} row(s) above the first label ({:?}) are in no section, and `{}` is \
             NOT NULL. Declare the column nullable to read them with no label",
            labels[0], tc.name
        )));
    }
    let mut spec = if cut_rows > 0 { with_tail(draft, cut_rows as u32) } else { draft.clone() };
    // Directly after the framing, before any row step the frame carries (a
    // repeated header dropped, a model's `fill_down`): the executor's step
    // then sees the table read here, and a fill cannot make a label a record.
    let at = crate::profile::framing_of(&spec).transforms.len();
    spec.transforms.insert(
        at,
        Transform::SectionLabels {
            column: header[0].clone(),
            into: tc.name.clone(),
            pattern: declared.pattern.clone(),
        },
    );
    let mut notes = vec![format!(
        "`{}`: {} row(s) holding only `{}`{SECTION_LABELS} ({}), and not as records: {}{}",
        tc.name,
        labels.len(),
        header[0],
        declared.declared(),
        quoted(&labels, 8),
        if above > 0 {
            format!("; {above} row(s) above the first label are in no section (NULL)")
        } else {
            String::new()
        }
    )];
    if let Some(first) = cut.first() {
        let short: String = first.trim().chars().take(60).collect();
        notes.push(format!(
            "{NOTES_UNDER}the last {} row(s) hold only `{}` (the first: \"{short}\") and no \
             record follows them, so they are not section labels — they are not read",
            cut.len(),
            header[0]
        ));
    }
    Ok(Some((spec, notes)))
}

/// Should a plan of tdy's own be made again for what the target says about
/// section labels? Two cases conformance cannot see. The plan reads labels
/// into a column the target does not declare so: the planner writes
/// `section_labels` only under a declaration, so that declaration has been
/// retracted. Or the target declares a column and the plan fills it with
/// nulls: it was made before the declaration, and only a plan sees whether
/// the member has labels to read. A plan that binds the column to one the
/// file holds stands — the reading is for a member without it.
pub(crate) fn sections_replan(spec: &ParseSpec, target: &Target) -> bool {
    let mut steps = spec.transforms.iter().filter_map(|t| match t {
        Transform::SectionLabels { into, .. } => Some(into),
        _ => None,
    });
    match (steps.next(), target.sections()) {
        (Some(into), Some(tc)) => tc.name != *into,
        (Some(_), None) => true,
        (None, Some(tc)) => match spec.columns.iter().find(|c| c.name == tc.name) {
            Some(c) => spec
                .transforms
                .iter()
                .any(|t| matches!(t, Transform::Constant { name, .. } if name == c.source_name())),
            None => true,
        },
        (None, None) => false,
    }
}

/// What every note about a column read from the member's name holds,
/// after the column.
pub(crate) const FROM_NAME: &str = ": read from the ";

/// A column the target declares as the member's name (`from = 'file_name'`,
/// `'file_stem'`, `'sheet'`): the value the executor will write in every row,
/// computed by its own function and type-checked here, before a row is read.
fn named_column(
    tc: &crate::target::TargetColumn,
    src: &crate::target::FromFile,
    path: &Path,
    extraction: &Extraction,
    header: &[String],
    target: &Target,
) -> Result<(ColumnSpec, String), Gap> {
    let what = src.what();
    let gap = |why: String| Gap::Untypable {
        column: tc.name.clone(),
        source: format!("the {what}"),
        want: render(&tc.dtype),
        why,
    };
    // `source_name` may only add a column, so a file that has one by this
    // name cannot be read; which of the two is meant is not tdy's to choose.
    if header.contains(&tc.name) {
        return Err(gap(format!(
            "the file has a column named `{}` itself, and the target says this column is the \
             {what} ({}); remove one of the two, or name the declared column differently",
            tc.name,
            src.declared()
        )));
    }
    let origin = engine::SourceRef {
        path: Some(path.to_path_buf()),
        sheet: match extraction {
            Extraction::Excel { sheet_name, .. } => sheet_name.clone(),
            _ => None,
        },
        region: None,
    };
    if src.part == crate::spec::SourcePart::Sheet && origin.sheet.is_none() {
        return Err(gap(if matches!(extraction, Extraction::Excel { .. }) {
            "this member's plan names no sheet".to_string()
        } else {
            "this member is not a workbook, so it has no sheet".to_string()
        }));
    }
    let whole = engine::source_value(&origin, &tc.name, src.part, None).map_err(|e| gap(e.to_string()))?;
    let value = match &src.pattern {
        None => whole.clone(),
        Some(p) => match engine::source_value(&origin, &tc.name, src.part, Some(p)) {
            Ok(v) => v,
            Err(_) => return Err(gap(format!("the pattern '{p}' does not match the {what} {whole:?}"))),
        },
    };
    if value.trim().is_empty() {
        return Err(gap(match &src.pattern {
            Some(p) => format!("the pattern '{p}' takes nothing from the {what} {whole:?}"),
            None => format!("the {what} is empty"),
        }));
    }
    let source = format!("the {what}");
    let (dtype, parse, _) = type_for(
        &Want { column: &tc.name, source: &source, dtype: &tc.dtype, nullable: tc.nullable, round: tc.round, year_pivot: tc.year_pivot, epoch: None, na: &[], keep_ws: false, formats: &tc.formats },
        &[value.as_str()],
        target.date_order,
        target.decimal_separator,
    )?;
    let note = format!("`{}`{FROM_NAME}{what}, as the target declares ({})", tc.name, src.declared());
    Ok((ColumnSpec { name: tc.name.clone(), source: None, dtype, nullable: tc.nullable, parse, pointer: None }, note))
}

/// Does `spec` make a column from the member's name that the target does not
/// declare so? The planner writes `source_name` only under a declaration, so
/// in a plan of its own only a declaration since retracted leaves one. (A
/// changed one is caught by conformance.)
pub(crate) fn undeclared_source(spec: &ParseSpec, target: &Target) -> bool {
    spec.transforms.iter().any(|t| match t {
        Transform::SourceName { name, .. } => {
            !target.columns.iter().any(|tc| tc.name == *name && tc.source.is_some())
        }
        _ => false,
    })
}

/// Up to `max` strings, each quoted, with a count of the rest.
fn quoted(items: &[String], max: usize) -> String {
    let shown: Vec<String> = items.iter().take(max).map(|h| format!("{h:?}")).collect();
    let more = items.len().saturating_sub(shown.len());
    format!("{}{}", shown.join(", "), if more > 0 { format!(", … {more} more") } else { String::new() })
}

/// Is this header cell one of the declared key column's keys?
///
/// Listed (`keys`), a key is a *value* and is matched as written: `q1` is
/// not `Q1`, or the key column would hold a spelling the declaration never
/// listed. Unlisted, it is a cell that reads as the key's type — or one whose
/// only failure alone is an ambiguity (`01/02/2021`), which the keys typed
/// together then settle or refuse: formats conflict only if they disagree on
/// a value in this file, and one cell is not the file.
fn key_candidate(key: &crate::target::TargetColumn, cell: &str, target: &Target) -> bool {
    let cell = cell.trim();
    if !key.keys.is_empty() {
        return key.keys.iter().any(|k| k.trim() == cell);
    }
    !matches!(
        cell_type(key, cell, target),
        Err(Gap::Untypable { .. } | Gap::NoCandidate { .. } | Gap::Wide { .. })
    )
}

/// Where a spec's unpivot into the target's declared wide pair takes a
/// column the declaration does not: `(key column, why)`. Conformance's
/// question (no I/O), asked of a sidecar a person wrote or the target
/// outlived.
pub fn wide_contradiction(spec: &ParseSpec, target: &Target) -> Option<(String, String)> {
    let wide = target.wide()?;
    let key = wide.key();
    spec.transforms.iter().find_map(|t| {
        let Transform::Unpivot { value_columns, .. } = t else { return None };
        // Which cells a header row holds over a column is not in the
        // column's name: under `row`, a plan checks them and this cannot.
        if wide.by_row() || !unpivot_declared(spec, t, &wide) {
            return None;
        }
        let stray: Vec<String> =
            value_columns.iter().filter(|c| !key_candidate(key, c, target)).cloned().collect();
        (!stray.is_empty()).then(|| {
            let rule = if key.keys.is_empty() {
                format!("does not read as {}", render(&key.dtype))
            } else {
                "is not among its `keys`".to_string()
            };
            (key.name.clone(), format!("the spec unpivots {}, which {rule}", quoted(&stray, 6)))
        })
    })
}

/// The header cells no declared column binds: `(position, the file's
/// spelling)`, blanks left out.
fn unclaimed_cells(target: &Target, origin: &[String]) -> Vec<(usize, String)> {
    let claimed: std::collections::HashSet<usize> = target
        .columns
        .iter()
        .flat_map(|tc| bind(tc, origin, target.match_mode))
        .map(|(i, _)| i)
        .collect();
    origin
        .iter()
        .enumerate()
        .filter(|(i, h)| !claimed.contains(i) && !h.trim().is_empty())
        .map(|(i, h)| (i, h.clone()))
        .collect()
}

/// Does this one header cell read as a value of `tc`'s declared type?
fn cell_reads_as(tc: &crate::target::TargetColumn, cell: &str, target: &Target) -> bool {
    cell_type(tc, cell, target).is_ok()
}

fn cell_type(
    tc: &crate::target::TargetColumn,
    cell: &str,
    target: &Target,
) -> Result<(DType, ValueParsing, Option<String>), Gap> {
    type_for(
        &Want { column: &tc.name, source: cell, dtype: &tc.dtype, nullable: false, round: tc.round, year_pivot: tc.year_pivot, epoch: tc.epoch, na: &tc.na_values, keep_ws: tc.keep_whitespace, formats: &tc.formats },
        &[cell],
        target.date_order,
        target.decimal_separator,
    )
}

/// The unclaimed header cells that read as `tc`'s type, for the hint that an
/// unbound column may be this file's *header*. Nothing for a text column:
/// every header reads as text, and that says nothing about the file.
fn reads_as(
    tc: &crate::target::TargetColumn,
    unclaimed: &[(usize, String)],
    target: &Target,
) -> Vec<String> {
    if matches!(tc.dtype, ArrowType::Utf8) {
        return Vec::new();
    }
    let cells: Vec<String> = unclaimed
        .iter()
        .filter(|(_, h)| cell_reads_as(tc, h.trim(), target))
        .map(|(_, h)| h.clone())
        .collect();
    if cells.len() >= 2 { cells } else { Vec::new() }
}

/// How the note about columns a wide reading left out begins. The pile
/// report shows it under the member: a column nothing reads is the one a
/// person has to see (`2021 (prov.)` does not read as a year).
pub const NOT_UNPIVOTED: &str = "not unpivoted, and in no declared column: ";

/// A member read through the target's declared wide reading.
struct WidePlan {
    /// The key columns: one, read from the unpivot's variable column, or one
    /// per declared header row, each read from a level of the unpivot.
    keys: Vec<ColumnSpec>,
    /// The value column, read from the unpivot's value column.
    value: ColumnSpec,
    /// The unpivoted columns, by their addressable names.
    value_columns: Vec<String>,
    /// The unpivot's variable column: the key itself, or — under keys by
    /// header row — a column nothing reads.
    variable: String,
    /// The header rows made columns (`row = 'k'`).
    levels: Vec<crate::spec::HeaderLevel>,
    notes: Vec<String>,
}

/// The header cells a wide reading takes as keys, and what it leaves.
struct WideKeys {
    /// `(position, the file's spelling)` of each column unpivoted.
    picked: Vec<(usize, String)>,
    /// The unclaimed columns left out, by the file's spelling.
    left: Vec<String>,
    keys: Vec<ColumnSpec>,
    variable: String,
    levels: Vec<crate::spec::HeaderLevel>,
    notes: Vec<String>,
    /// Why the left-out columns are no keys, for the note that lists them.
    left_why: String,
    /// How the reading is declared, for the note that says it was taken.
    declared: String,
}

/// Plan the declared wide reading over one probe.
///
/// `None` when it does not apply: the target declares none, or the member
/// has one of its columns by name (it is then read by name, and a column
/// still missing is the ordinary gap). Otherwise the plan, or why the member
/// cannot be read wide.
///
/// What is checked, and with what: which header cells are keys by building
/// the key column over them with the executor's own function, one type and
/// one format for all of them; that no two are the same key; and that every
/// cell under them builds as the value column. What is *not* checked, because
/// nothing in the file could: that those cells are the value column's
/// measure. The target's declaration says so, and is what authorises it.
fn plan_wide(target: &Target, probe: &Probe) -> Option<Result<WidePlan, Vec<Gap>>> {
    let wide = target.wide()?;
    let mode = target.match_mode;
    let value = wide.value;
    if !bind(value, &probe.origin, mode).is_empty()
        || wide.keys.iter().any(|k| !bind(k, &probe.origin, mode).is_empty())
    {
        return None;
    }
    let found = if wide.by_row() { wide_keys_by_row(target, &wide, probe) } else { wide_keys(target, &wide, probe) };
    let WideKeys { picked, left, keys, variable, levels, mut notes, left_why, declared } = match found {
        Ok(k) => k,
        Err(gaps) => return Some(Err(gaps)),
    };

    // The cells under them, typed together: one column, so one convention.
    let column_cells = |at: usize| -> Vec<&str> {
        probe.rows.iter().map(|r| r.get(at).map(String::as_str).unwrap_or("")).collect()
    };
    let want_value = |source: &'_ str, values: &[&str]| {
        type_for(
            &Want { column: &value.name, source, dtype: &value.dtype, nullable: value.nullable, round: value.round, year_pivot: value.year_pivot, epoch: None, na: &value.na_values, keep_ws: value.keep_whitespace, formats: &value.formats },
            values,
            target.date_order,
            target.decimal_separator,
        )
    };
    let all: Vec<&str> = picked.iter().flat_map(|(at, _)| column_cells(*at)).collect();
    let (value_dtype, value_parse, value_note) = match want_value("the cells under the header", &all) {
        Ok(t) => t,
        Err(joint) => {
            // Name the column the failure is in, when one alone fails: the
            // joint check counts rows across every unpivoted column.
            let own = picked.iter().find_map(|(at, h)| want_value(h, &column_cells(*at)).err());
            return Some(Err(vec![own.unwrap_or(joint)]));
        }
    };

    notes.extend(value_note);
    notes.push(format!(
        "{} and `{}`: read from a wide layout, as the target declares ({declared}) — {} \
         column(s) unpivoted: {}",
        keys.iter().map(|k| format!("`{}`", k.name)).collect::<Vec<_>>().join(", "),
        value.name,
        picked.len(),
        quoted(&picked.iter().map(|(_, h)| h.clone()).collect::<Vec<_>>(), 12),
    ));
    if !left.is_empty() {
        notes.push(format!("{NOT_UNPIVOTED}{} — {left_why}", quoted(&left, 12)));
    }
    Some(Ok(WidePlan {
        keys,
        value: ColumnSpec {
            name: value.name.clone(),
            source: Some(value.name.clone()),
            dtype: value_dtype,
            nullable: value.nullable,
            parse: value_parse,
            pointer: None,
        },
        value_columns: picked
            .iter()
            .map(|(at, h)| probe.header.get(*at).cloned().unwrap_or_else(|| h.clone()))
            .collect(),
        variable,
        levels,
        notes,
    }))
}

/// Fewer than two key columns: a wide table has at least two.
fn too_few_keys(found: usize, read: &str, unclaimed: &[(usize, String)]) -> String {
    format!(
        "{found} of the file's unclaimed header cell(s) {read}, and a wide table has at least \
         two: [{}]\n    \
         If the member has this column under another name, add that name to its \
         `matches`; otherwise the member is not wide and needs a sidecar of its own.",
        quoted(&unclaimed.iter().map(|(_, h)| h.clone()).collect::<Vec<_>>(), 12),
    )
}

/// The keys of a wide reading whose key column is the header cell itself.
fn wide_keys(target: &Target, wide: &crate::target::WideDecl<'_>, probe: &Probe) -> Result<WideKeys, Vec<Gap>> {
    let key = wide.key();
    let refuse = |why: String| Err(vec![Gap::Wide { column: key.name.clone(), why }]);

    let unclaimed = unclaimed_cells(target, &probe.origin);
    // A key column that lists its keys (`keys`) takes exactly those; one
    // that does not takes every unclaimed header cell that reads as its type.
    let is_key = |cell: &str| key_candidate(key, cell, target);
    type Cells<'a> = Vec<&'a (usize, String)>;
    let (keys, left_out): (Cells<'_>, Cells<'_>) = unclaimed.iter().partition(|(_, h)| is_key(h));
    let left: Vec<String> = left_out.iter().map(|(_, h)| h.clone()).collect();
    if keys.len() < 2 {
        let read = if key.keys.is_empty() {
            format!("read as {}", render(&key.dtype))
        } else {
            "are among the header cells its `keys` lists".to_string()
        };
        return refuse(too_few_keys(keys.len(), &read, &unclaimed));
    }

    // The keys, typed together: one format for every header cell.
    let cells: Vec<&str> = keys.iter().map(|(_, h)| h.trim()).collect();
    let (key_dtype, key_parse, key_note) = type_for(
        &Want { column: &key.name, source: "the header", dtype: &key.dtype, nullable: false, round: key.round, year_pivot: key.year_pivot, epoch: key.epoch, na: &[], keep_ws: false, formats: &key.formats },
        &cells,
        target.date_order,
        target.decimal_separator,
    )
    .map_err(|g| vec![g])?;
    let key_spec = ColumnSpec {
        name: key.name.clone(),
        source: Some(key.name.clone()),
        dtype: key_dtype,
        nullable: key.nullable,
        parse: key_parse,
        pointer: None,
    };
    // Two header cells that are one key would be two rows per key, and
    // nothing says which holds the value. Compared as the typed values, so
    // `1.2.2021` and `01.02.2021` are the same day.
    if let Ok((_, array)) = engine::build_column_at(&key_spec, &cells, 0) {
        let mut seen: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
        for (i, cell) in cells.iter().enumerate() {
            let typed = datafusion::arrow::util::display::array_value_to_string(&array, i)
                .unwrap_or_else(|_| cell.to_string());
            if let Some(first) = seen.insert(typed.clone(), cell) {
                return refuse(format!(
                    "the header cells {first:?} and {cell:?} are the same `{}` ({typed}): \
                     unpivoted, each row would appear twice under one key, with nothing to \
                     say which holds the value",
                    key.name
                ));
            }
        }
    }
    Ok(WideKeys {
        picked: keys.iter().map(|(at, h)| (*at, h.clone())).collect(),
        left,
        keys: vec![key_spec],
        variable: key.name.clone(),
        levels: Vec::new(),
        notes: key_note.into_iter().collect(),
        left_why: if key.keys.is_empty() {
            format!("their header cells do not read as `{}` ({})", key.name, render(&key.dtype))
        } else {
            format!("`{}`'s `keys` does not list them (a key is matched as written)", key.name)
        },
        declared: "from = 'header' / 'cells'".to_string(),
    })
}

/// The keys of a wide reading under a header in several rows, each key
/// column one row of it (`row = 'k'`).
///
/// A column is unpivoted when every key that can say so accepts its cell: a
/// typed key whose row's cell reads as its type, a listed one whose cell is
/// listed. A TEXT key that lists nothing takes whatever its row holds over
/// those columns — empty included, as NULL, where it is nullable.
fn wide_keys_by_row(target: &Target, wide: &crate::target::WideDecl<'_>, probe: &Probe) -> Result<WideKeys, Vec<Gap>> {
    let refuse = |why: String| Err(vec![Gap::Wide { column: wide.key().name.clone(), why }]);
    let height = target.header_rows.unwrap_or(0) as usize;
    let Some(read) = probe.levels.as_ref().filter(|l| l.depth() == height) else {
        return refuse(format!(
            "the target declares keys by header row (row = '…', header_rows = '{height}'), and \
             this frame's header was not promoted from {height} rows"
        ));
    };
    let row_of = |k: &crate::target::TargetColumn| k.header_row.unwrap_or(1) as usize - 1;
    let unclaimed = unclaimed_cells(target, &probe.origin);
    type Cells<'a> = Vec<&'a (usize, String)>;
    let (picked, left_out): (Cells<'_>, Cells<'_>) =
        unclaimed.iter().partition(|(at, _)| row_keys_accept(wide, &read.column(*at), target));
    let left: Vec<String> = left_out.iter().map(|(_, h)| h.clone()).collect();
    let deciding: Vec<String> = wide
        .keys
        .iter()
        .filter(|k| key_decides(k))
        .map(|k| {
            if k.keys.is_empty() {
                format!("row {} reads as `{}` ({})", row_of(k) + 1, k.name, render(&k.dtype))
            } else {
                format!("row {} is among `{}`'s `keys`", row_of(k) + 1, k.name)
            }
        })
        .collect();
    if picked.len() < 2 {
        return refuse(too_few_keys(
            picked.len(),
            &format!("head a column whose header {}", deciding.join(" and ")),
            &unclaimed,
        ));
    }

    // Each key column, typed over its row's cells: one format per row.
    let mut keys: Vec<ColumnSpec> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut typed: Vec<Vec<String>> = vec![Vec::new(); picked.len()];
    for k in &wide.keys {
        let cells: Vec<&str> = picked.iter().map(|(at, _)| read.column(*at)[row_of(k)]).collect();
        // A row that does not say which columns are keys may be empty over
        // one of them: a NULL, where the column allows it.
        if let Some(i) = cells.iter().position(|c| c.is_empty()) {
            if !k.nullable {
                return refuse(format!(
                    "the column {:?} would be unpivoted and holds nothing in header row {}, \
                     which `{}` reads, and `{}` is NOT NULL\n    \
                     Declare `{}` nullable to read it as NULL there, or bind that column to \
                     a declared column by name (`matches`) to leave it out of the reading.",
                    picked[i].1,
                    row_of(k) + 1,
                    k.name,
                    k.name,
                    k.name
                ));
            }
        }
        let (dtype, parse, note) = type_for(
            &Want { column: &k.name, source: &format!("header row {}", row_of(k) + 1), dtype: &k.dtype, nullable: k.nullable, round: k.round, year_pivot: k.year_pivot, epoch: k.epoch, na: &[], keep_ws: false, formats: &k.formats },
            &cells,
            target.date_order,
            target.decimal_separator,
        )
        .map_err(|g| vec![g])?;
        notes.extend(note);
        let spec = ColumnSpec {
            name: k.name.clone(),
            source: Some(k.name.clone()),
            dtype,
            nullable: k.nullable,
            parse,
            pointer: None,
        };
        if let Ok((_, array)) = engine::build_column_at(&spec, &cells, 0) {
            for (i, cell) in cells.iter().enumerate() {
                typed[i].push(
                    datafusion::arrow::util::display::array_value_to_string(&array, i)
                        .unwrap_or_else(|_| cell.to_string()),
                );
            }
        }
        keys.push(spec);
    }
    // Two columns with the same cells in every declared row are one key
    // twice: two rows per key, and nothing says which holds the value.
    let mut seen: std::collections::HashMap<&Vec<String>, &str> = std::collections::HashMap::new();
    for (i, tuple) in typed.iter().enumerate() {
        if let Some(first) = seen.insert(tuple, &picked[i].1) {
            return refuse(format!(
                "the columns {first:?} and {:?} hold the same header cells in the declared \
                 row(s) ({}): unpivoted, each row would appear twice under one key, with \
                 nothing to say which holds the value\n    \
                 If another row of the header tells them apart, declare a column for it \
                 (from = 'header', row = '…').",
                picked[i].1,
                tuple.join(" | ")
            ));
        }
    }
    // The unpivot's own variable column is read by nothing; it only needs a
    // name no column has.
    let mut variable = "_header".to_string();
    while probe.header.contains(&variable) || target.columns.iter().any(|c| c.name == variable) {
        variable.insert(0, '_');
    }
    Ok(WideKeys {
        picked: picked.iter().map(|(at, h)| (*at, h.clone())).collect(),
        left,
        keys,
        variable,
        levels: wide
            .keys
            .iter()
            .map(|k| crate::spec::HeaderLevel { row: row_of(k) as u32 + 1, name: k.name.clone() })
            .collect(),
        notes,
        left_why: format!("a column is unpivoted when, in its header, {}", deciding.join(" and ")),
        declared: format!(
            "from = 'header', {}; 'cells'",
            wide.keys
                .iter()
                .map(|k| format!("row = '{}'", row_of(k) + 1))
                .collect::<Vec<_>>()
                .join(" / ")
        ),
    })
}

/// A column's values as its declared `pointer` reads them, `None` when it
/// declares none. The executor's own function does the reading
/// ([`engine::json_pointer_value`]), so a value that resolves here resolves
/// identically there: nothing is a null, an object or an array is the error
/// it is in a sidecar. On a member not read as JSON the sidecar's own rule
/// refuses the pointer.
fn pointed_values(
    tc: &crate::target::TargetColumn,
    extraction: &Extraction,
    raw: &[&str],
) -> Result<Option<Vec<String>>, String> {
    let Some(ptr) = &tc.pointer else { return Ok(None) };
    if !matches!(extraction, Extraction::Json { .. }) {
        return Err(format!(
            "`pointer` reads inside a JSON value, and this file is read as {}",
            extraction.format_name()
        ));
    }
    raw.iter()
        .enumerate()
        .map(|(i, v)| engine::json_pointer_value(v, ptr, i + 1).map_err(|e| format!("{e:#}")))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// The post-transform header and body the executor will see, capped.
fn probe(path: &Path, draft: &ParseSpec, limits: Limits) -> Result<Probe> {
    let opts = ExtractOpts::capped(limits, sniff::PROBE_ROWS);
    let mut table = engine::extract(&draft.extraction, path, &opts)
        .with_context(|| format!("extracting {}", path.display()))?;
    engine::apply_spec_transforms(&mut table, &draft.transforms)?;
    table.ensure_header()?;
    let header = table.header.clone().unwrap_or_default();
    let origin = table.header_origin.clone().unwrap_or_else(|| header.clone());
    Ok(Probe { header, origin, rows: table.rows, levels: table.header_levels })
}

/// The table the executor will see, plus the header as the file spelt it.
struct Probe {
    /// Addressable names — duplicates disambiguated, so a spec can name them.
    header: Vec<String>,
    /// The file's own spelling, where a duplicate is still a duplicate.
    origin: Vec<String>,
    rows: Vec<Vec<String>>,
    /// The rows the header was promoted from, when `promote_header` made it.
    levels: Option<engine::HeaderLevels>,
}

/// Header cells that supply a declared column name.
///
/// Returns *all* of them: two matches is information the caller needs, not a
/// tie to break.
fn bind(
    tc: &crate::target::TargetColumn,
    header: &[String],
    mode: MatchMode,
) -> Vec<(usize, String)> {
    // The column's own name first, then each declared alias in the order the
    // user wrote them. Tiers are tried in order and the first that matches
    // anything wins: an alias list is a statement of preference, so a file
    // carrying both `Betrag` and `Amount` uses whichever was declared first
    // rather than being called ambiguous.
    let names: Vec<&String> = std::iter::once(&tc.name).chain(tc.matches.iter()).collect();

    let at = |pred: &dyn Fn(&str) -> bool| -> Vec<(usize, String)> {
        header
            .iter()
            .enumerate()
            .filter(|(_, h)| pred(h))
            .map(|(i, h)| (i, h.clone()))
            .collect()
    };

    for want in names {
        let hits = at(&|h| h == want);
        if !hits.is_empty() {
            return hits;
        }
        if mode == MatchMode::Exact {
            continue;
        }
        let w = crate::target::norm(want);
        let hits = at(&|h| crate::target::norm(h) == w);
        if !hits.is_empty() {
            return hits;
        }
        // The sniffer sanitises names for SQL (lowercase, ASCII-folded), so a
        // target written in that style must still bind to the raw header.
        let hits = at(&|h| sniff::sanitize(h) == *want);
        if !hits.is_empty() {
            return hits;
        }
    }
    Vec::new()
}

/// Which declared columns are *values* of one column of this file, and which.
///
/// The signature of a long-format file meeting a wide target: `q1` and `q2`
/// are not missing, they are the values of a `quarter` column. One name alone
/// is not a signature — a `Kind` column holding `total` is a category, and a
/// `Total` label interleaved in a key column is a subtotal — so it takes at
/// least two declared names in the *same* column. Judged over the whole
/// probe, because a long file sorted by its key has every `Q1` before the
/// first `Q2`, and a bounded prefix would diagnose one column and send the
/// reader after a `matches` spelling for the other.
///
/// "Is this value the column's name?" is the planner's own question, so it
/// gets the planner's own answer: `bind`'s ladder — the file's spelling,
/// then `norm`, then `sanitize` — under the target's `match` mode, over the
/// column's name and its declared aliases alike.
///
/// Returns each long-form column's name mapped to the file column that holds
/// it. Computed once per file for every unbound declared column, `if_missing`
/// ones included: a null-filled `q1` still counts toward `q2`'s diagnosis.
fn long_form_holders(
    unbound: &[&crate::target::TargetColumn],
    header: &[String],
    rows: &[Vec<String>],
    mode: MatchMode,
) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if unbound.len() < 2 {
        return out;
    }
    let same = |value: &str, want: &str| -> bool {
        let value = value.trim();
        value == want
            || (mode != MatchMode::Exact
                && (crate::target::norm(value) == crate::target::norm(want)
                    || sniff::sanitize(value) == want))
    };
    for (i, holder) in header.iter().enumerate() {
        let values: std::collections::HashSet<&str> =
            rows.iter().filter_map(|r| r.get(i)).map(|v| v.trim()).collect();
        let held: Vec<&str> = unbound
            .iter()
            .filter(|tc| {
                std::iter::once(&tc.name)
                    .chain(tc.matches.iter())
                    .any(|want| values.iter().any(|v| same(v, want)))
            })
            .map(|tc| tc.name.as_str())
            .collect();
        if held.len() >= 2 {
            for name in held {
                out.entry(name.to_string()).or_insert_with(|| holder.clone());
            }
        }
    }
    out
}

pub(crate) fn render(t: &ArrowType) -> String {
    match t {
        ArrowType::Utf8 => "TEXT".into(),
        ArrowType::Boolean => "BOOLEAN".into(),
        ArrowType::Int64 => "BIGINT".into(),
        ArrowType::Float64 => "DOUBLE".into(),
        ArrowType::Decimal128(p, s) => format!("DECIMAL({p},{s})"),
        ArrowType::Date32 => "DATE".into(),
        ArrowType::Timestamp(_, None) => "TIMESTAMP".into(),
        ArrowType::Timestamp(_, Some(tz)) => format!("TIMESTAMP WITH TIME ZONE {tz}"),
        other => format!("{other}"),
    }
}

/// The `DType` for a column that will hold nothing but nulls.
///
/// The formats are inert — no value is ever parsed — but a `DType::Date`
/// must carry *some* format, so it carries the conventional one. What matters
/// is that `engine::schema_of` maps the result onto exactly the target's
/// Arrow type, which conformance then checks like any other column.
fn null_fill_dtype(want: &ArrowType) -> DType {
    match want {
        ArrowType::Utf8 => DType::Utf8,
        ArrowType::Boolean => DType::Bool,
        ArrowType::Int64 => DType::Int64,
        ArrowType::Float64 => DType::Float64,
        ArrowType::Decimal128(p, s) => DType::Decimal { precision: *p, scale: *s },
        ArrowType::Date32 => DType::Date { format: "%Y-%m-%d".into() },
        ArrowType::Timestamp(_, tz) => DType::Timestamp {
            format: "%Y-%m-%d %H:%M:%S".into(),
            timezone: tz.as_ref().map(|z| z.to_string()),
        },
        // `Target::parse` only produces the types above; anything else is a
        // bug there, and conformance would refuse the spec anyway.
        other => unreachable!("target declared unplannable type {other:?}"),
    }
}

/// The note recording which column of the file supplied a declared column.
///
/// It is machinery rather than a message — the CLI hides these and prints the
/// mapping as a table — so both halves live here. The filter used to be
/// "starts with a backtick", which also swallowed the rounding note, the one
/// note in the whole planner that says a value was changed.
pub fn binding_note(column: &str, source: &str) -> String {
    format!("`{column}` <- {source:?}")
}

/// Is this note one of `binding_note`'s, and therefore already shown?
pub fn is_binding_note(n: &str) -> bool {
    n.starts_with('`') && n.contains("` <- ")
}

fn na() -> Vec<String> {
    sniff::NA_TOKENS.iter().map(|s| s.to_string()).collect()
}

/// Everything the type-checker needs about one column, so the functions that
/// pass it around stay readable (and inside clippy's argument limit).
struct Ctx<'a> {
    column: &'a str,
    source: &'a str,
    nullable: bool,
    values: &'a [&'a str],
    base: ValueParsing,
    date_order: Option<DateOrder>,
    decimal_separator: Option<char>,
    year_pivot: Option<u8>,
    formats: &'a [String],
}

/// Can these values produce the declared type, and how?
///
/// Nothing here *infers* a type — the target already said what it wants. Each
/// candidate is checked by building the column with the executor's own
/// function, so anything accepted here parses identically at execution.
/// What a declared column asks of a source column: the name, the file's
/// spelling, the Arrow type, nullability, and whether rounding onto the
/// scale is declared. One struct rather than five parameters, for the same
/// reason `Ctx` exists.
struct Want<'a> {
    column: &'a str,
    source: &'a str,
    dtype: &'a ArrowType,
    nullable: bool,
    round: bool,
    /// The target's declared century window, which is what lets the
    /// two-digit-year formats be tried at all.
    year_pivot: Option<u8>,
    /// The target's declared count unit: the only reading tried.
    epoch: Option<EpochUnit>,
    /// The target's declared missing-value tokens for the column.
    na: &'a [String],
    /// The target declares `whitespace = 'keep'` for the column.
    keep_ws: bool,
    /// The target's declared layouts of a date column: the only ones tried.
    formats: &'a [String],
}

/// The two-digit-year date formats, tried only under a declared `year_pivot`:
/// every day/month/year order for each separator. A short list is a silent
/// choice of order — with only `%y-%m-%d` for dashes, `15-03-24` under a
/// declared `dmy` read as 2015-03-24 with nothing to disagree with it. With
/// all three, the orders that parse disagree and `date_order` settles them,
/// or the column is refused as ambiguous.
const DATE_FORMATS_2Y: &[&str] = &[
    "%d.%m.%y", "%m.%d.%y", "%y.%m.%d",
    "%d/%m/%y", "%m/%d/%y", "%y/%m/%d",
    "%d-%m-%y", "%m-%d-%y", "%y-%m-%d",
];

/// Each of [`DATE_FORMATS_2Y`] with each time-of-day form `sniff::TS_FORMATS`
/// pairs with a date.
const TS_FORMATS_2Y: &[&str] = &[
    "%d.%m.%y %H:%M:%S", "%d.%m.%yT%H:%M:%S", "%d.%m.%y %H:%M:%S%.f",
    "%d.%m.%yT%H:%M:%S%.f", "%d.%m.%y %H:%M", "%m.%d.%y %H:%M:%S",
    "%m.%d.%yT%H:%M:%S", "%m.%d.%y %H:%M:%S%.f", "%m.%d.%yT%H:%M:%S%.f",
    "%m.%d.%y %H:%M", "%y.%m.%d %H:%M:%S", "%y.%m.%dT%H:%M:%S",
    "%y.%m.%d %H:%M:%S%.f", "%y.%m.%dT%H:%M:%S%.f", "%y.%m.%d %H:%M",
    "%d/%m/%y %H:%M:%S", "%d/%m/%yT%H:%M:%S", "%d/%m/%y %H:%M:%S%.f",
    "%d/%m/%yT%H:%M:%S%.f", "%d/%m/%y %H:%M", "%m/%d/%y %H:%M:%S",
    "%m/%d/%yT%H:%M:%S", "%m/%d/%y %H:%M:%S%.f", "%m/%d/%yT%H:%M:%S%.f",
    "%m/%d/%y %H:%M", "%y/%m/%d %H:%M:%S", "%y/%m/%dT%H:%M:%S",
    "%y/%m/%d %H:%M:%S%.f", "%y/%m/%dT%H:%M:%S%.f", "%y/%m/%d %H:%M",
    "%d-%m-%y %H:%M:%S", "%d-%m-%yT%H:%M:%S", "%d-%m-%y %H:%M:%S%.f",
    "%d-%m-%yT%H:%M:%S%.f", "%d-%m-%y %H:%M", "%m-%d-%y %H:%M:%S",
    "%m-%d-%yT%H:%M:%S", "%m-%d-%y %H:%M:%S%.f", "%m-%d-%yT%H:%M:%S%.f",
    "%m-%d-%y %H:%M", "%y-%m-%d %H:%M:%S", "%y-%m-%dT%H:%M:%S",
    "%y-%m-%d %H:%M:%S%.f", "%y-%m-%dT%H:%M:%S%.f", "%y-%m-%d %H:%M",
];

/// [`type_one`], and for a nullable column that fails, the hint that names
/// `na_values`: when the column holds cells with no digit and no letter in
/// them (`.....`, `…`, `*`) and reading exactly those as NULL makes it type,
/// the gap says so. A hint, never the reading — which token means "no value"
/// is the source's convention, and the declaration is where a person says it.
fn type_for(
    req: &Want<'_>,
    values: &[&str],
    date_order: Option<DateOrder>,
    decimal_separator: Option<char>,
) -> Result<(DType, ValueParsing, Option<String>), Gap> {
    let first = type_one(req, values, date_order, decimal_separator);
    let Err(Gap::Untypable { column, source, want, why }) = first else { return first };
    let mut marks: Vec<String> = Vec::new();
    if req.nullable {
        for v in values.iter().map(|v| v.trim()) {
            let mark = !v.is_empty() && !v.chars().any(char::is_alphanumeric);
            if mark && !marks.iter().any(|m| m == v) && !req.na.iter().any(|n| n.eq_ignore_ascii_case(v)) {
                marks.push(v.to_string());
            }
        }
    }
    let cures = !marks.is_empty() && marks.len() <= 4 && {
        let na: Vec<String> = req.na.iter().cloned().chain(marks.iter().cloned()).collect();
        let with = Want {
            column: req.column,
            source: req.source,
            dtype: req.dtype,
            nullable: req.nullable,
            round: req.round,
            year_pivot: req.year_pivot,
            epoch: req.epoch,
            na: &na,
            keep_ws: req.keep_ws,
            formats: req.formats,
        };
        type_one(&with, values, date_order, decimal_separator).is_ok()
    };
    let why = if cures {
        format!(
            "{why}\n    {} {} no digit and no letter; if that is how this source writes \
             \"no value\", declare it by adding `na_values = '{}'` to the OPTIONS of `{column}`",
            marks.iter().map(|m| format!("{m:?}")).collect::<Vec<_>>().join(", "),
            if marks.len() == 1 { "holds" } else { "hold" },
            marks.join(", ")
        )
    } else {
        why
    };
    Err(Gap::Untypable { column, source, want, why })
}

fn type_one(
    req: &Want<'_>,
    values: &[&str],
    date_order: Option<DateOrder>,
    decimal_separator: Option<char>,
) -> Result<(DType, ValueParsing, Option<String>), Gap> {
    let Want { column, source, dtype: want, nullable, round, year_pivot, epoch, na: declared_na, keep_ws, formats } = *req;
    let untypable = |why: String| Gap::Untypable {
        column: column.to_string(),
        source: source.to_string(),
        want: render(want),
        why,
    };

    // Every candidate carries the NA vocabulary: a blank cell is a null, not
    // an unparseable value, in every type.
    // Typed columns carry the NA vocabulary, because there those tokens
    // cannot be values. A **text** column gets none, for exactly the reason
    // `sniff` gives where it makes the same choice: "NA" is Namibia, "-" is a
    // valid label, and nulling a real string is data loss no later step can
    // undo. This carried the vocabulary onto every type at first, which
    // quietly emptied text cells reading `NA`, `none` or `nil`.
    // A declared token is another matter: the reviewed target says what the
    // source writes for "no value", in a text column as in any other.
    let mut base = if matches!(want, ArrowType::Utf8) {
        ValueParsing::default()
    } else {
        ValueParsing { na_values: na(), ..ValueParsing::default() }
    };
    base.keep_whitespace = keep_ws && matches!(want, ArrowType::Utf8);
    for token in declared_na {
        if !base.na_values.iter().any(|n| n.eq_ignore_ascii_case(token)) {
            base.na_values.push(token.clone());
        }
    }
    let ctx = Ctx {
        column,
        source,
        nullable,
        values,
        base: base.clone(),
        date_order,
        decimal_separator,
        year_pivot,
        formats,
    };

    // A declared count is the only reading of the column: the format is
    // `%s`, as `validate()` asks of an epoch, and nothing else is tried.
    if let (Some(unit), ArrowType::Date32 | ArrowType::Timestamp(..)) = (epoch, want) {
        let dtype = match want {
            ArrowType::Timestamp(_, tz) => {
                DType::Timestamp { format: "%s".into(), timezone: tz.as_ref().map(|z| z.to_string()) }
            }
            _ => DType::Date { format: "%s".into() },
        };
        // A declared decimal separator reaches a count as it reaches a
        // number: `45000,5` under `decimal_separator = ','` is noon.
        let thousands = ctx.decimal_separator.map(|d| if d == ',' { '.' } else { ',' });
        let parse = ValueParsing {
            epoch: Some(unit),
            decimal_separator: ctx.decimal_separator,
            thousands_separator: thousands,
            ..base
        };
        let (d, p) = check_one(&ctx, dtype, parse).map_err(untypable)?;
        let unit_name = serde_json::to_value(unit)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let what = match unit {
            EpochUnit::ExcelDays => "spreadsheet serial days",
            EpochUnit::Seconds => "seconds since 1970",
            EpochUnit::Milliseconds => "milliseconds since 1970",
            EpochUnit::Microseconds => "microseconds since 1970",
        };
        return Ok((d, p, Some(format!("`{column}`: read as {what} (epoch {unit_name}), as the target declares"))));
    }

    match want {
        // Anything is text. No candidate can fail, so there is nothing to check.
        ArrowType::Utf8 => Ok((DType::Utf8, base, None)),

        ArrowType::Boolean => check_one(&ctx, DType::Bool, base)
            .map(|(d, p)| (d, p, None))
            .map_err(untypable),

        ArrowType::Int64 => {
            // A grouped integer ("1'234") is still an integer; the separator
            // has to be declared for it to parse.
            let mut cands = vec![base.clone()];
            if let Some(f) = numfmt::infer(values) {
                if f.thousands.is_some() && !f.ambiguous {
                    cands.push(ValueParsing { thousands_separator: f.thousands, ..base.clone() });
                }
            }
            first_ok(&ctx, DType::Int64, cands).map_err(untypable)
        }

        ArrowType::Float64 => {
            let cands = numeric_candidates(&ctx)?;
            first_ok(&ctx, DType::Float64, cands).map_err(untypable)
        }

        ArrowType::Decimal128(p, s) => {
            let cands = numeric_candidates(&ctx)?;
            let dtype = DType::Decimal { precision: *p, scale: *s };
            let (d, mut parse, _) = first_ok(&ctx, dtype, cands).map_err(untypable)?;
            // Rounding is a value change. Declared, it happens and is said
            // out loud; undeclared, a value that would need it is a gap
            // naming the value — and the spec carries `round = "error"`, so
            // a value the probe never saw is refused at verification and at
            // execution rather than rounded silently.
            let over: Vec<&str> = values
                .iter()
                .copied()
                .filter(|v| !sniff::is_na(v) && frac_digits(v, &parse) > *s as usize)
                .collect();
            if !over.is_empty() && !round {
                return Err(untypable(format!(
                    "{} of {} sampled value(s) carry more than {s} fractional digits (e.g. {:?}); \
                     rounding is a value change, so declare it:\n      {column} DECIMAL({p},{s}) \
                     OPTIONS(round = 'half_away')",
                    over.len(),
                    values.iter().filter(|v| !sniff::is_na(v)).count(),
                    over[0].trim()
                )));
            }
            parse.round = Some(if round { Rounding::HalfAway } else { Rounding::Error });
            let note = (!over.is_empty()).then(|| {
                format!(
                    "`{column}`: some values carry more than {s} fractional digits and are \
                     rounded half away from zero, as the target declares"
                )
            });
            Ok((d, parse, note))
        }

        ArrowType::Date32 => dated(&ctx, want, sniff::DATE_FORMATS, DATE_FORMATS_2Y, |f| DType::Date {
            format: f.to_string(),
        }),

        ArrowType::Timestamp(_, tz) => {
            let zone = tz.as_ref().map(|z| z.to_string());
            dated(&ctx, want, sniff::TS_FORMATS, TS_FORMATS_2Y, move |f| DType::Timestamp {
                format: f.to_string(),
                timezone: zone.clone(),
            })
        }

        other => Err(untypable(format!("tdy cannot produce {other}"))),
    }
}

/// Separator conventions worth trying, or a refusal.
///
/// `numfmt::infer` decides by shape rather than by trial — it is what stops
/// `1,5` becoming `15` — and it reports `ambiguous` when *nothing in the
/// column settles which character is the decimal point*. That verdict has to
/// be honoured, not stepped around.
///
/// It was stepped around, and the consequence was the worst class of bug this
/// project has: a German column of thousands (`1.234`, `2.750`, `12.500`) was
/// accepted with no gap, no note and no review flag, and read a thousand times
/// too small — a plausible, stable, repeatable wrong number. The plain
/// candidate was pushed unconditionally after the inferred one was dropped, so
/// the dot `infer` had explicitly refused to classify was silently read as a
/// decimal point. The sniffer flags exactly this file at confidence 0.70; the
/// planner said "fits".
///
/// So ambiguity is a gap, exactly as it is for dates in `pick_format`, and a
/// dataset-level `decimal_separator` resolves it the way `date_order` resolves
/// a date — a human saying which convention their exports use.
fn numeric_candidates(ctx: &Ctx<'_>) -> Result<Vec<ValueParsing>, Gap> {
    let mut out = Vec::new();
    if let Some(f) = numfmt::infer(ctx.values) {
        if f.ambiguous {
            // Declared? Then it is settled, and both readings are offered in
            // the declared order.
            if let Some(dec) = ctx.decimal_separator {
                let thousands = if dec == ',' { Some('.') } else { Some(',') };
                out.push(ValueParsing {
                    decimal_separator: Some(dec),
                    thousands_separator: thousands,
                    ..ctx.base.clone()
                });
                out.push(ValueParsing { decimal_separator: Some(dec), ..ctx.base.clone() });
                return Ok(out);
            }
            let sep = f.decimal.or(f.thousands).unwrap_or('.');
            let example = ctx
                .values
                .iter()
                .find(|v| v.contains(sep))
                .map(|v| format!("e.g. {v:?}"))
                .unwrap_or_default();
            return Err(Gap::AmbiguousSeparator {
                column: ctx.column.to_string(),
                source: ctx.source.to_string(),
                separator: sep,
                example,
            });
        }
        if f.decimal.is_some() || f.thousands.is_some() {
            out.push(ValueParsing {
                decimal_separator: f.decimal,
                thousands_separator: f.thousands,
                ..ctx.base.clone()
            });
        }
    }
    out.push(ctx.base.clone());
    Ok(out)
}

fn frac_digits(v: &str, p: &ValueParsing) -> usize {
    numfmt::frac_digits_with(v.trim(), p.decimal_separator, p.thousands_separator)
}

/// The day/month/year order a format implies, if it has one.
fn field_order(f: &str) -> Option<DateOrder> {
    let (mut d, mut m, mut y) = (None, None, None);
    let bytes: Vec<char> = f.chars().collect();
    for (i, w) in bytes.windows(2).enumerate() {
        if w[0] != '%' {
            continue;
        }
        match w[1] {
            'd' => d = Some(i),
            'm' | 'b' | 'B' => m = Some(i),
            'Y' | 'y' => y = Some(i),
            _ => {}
        }
    }
    match (d, m, y) {
        (Some(d), Some(m), Some(y)) => {
            if y < d && y < m {
                Some(DateOrder::Ymd)
            } else if d < m {
                Some(DateOrder::Dmy)
            } else {
                Some(DateOrder::Mdy)
            }
        }
        _ => None,
    }
}

/// A date or timestamp column: the four-digit formats, plus the two-digit
/// ones when the target declares a century window.
///
/// Undeclared, a two-digit year is never read — its century is a fact no
/// value in the file states — and a column that only a two-digit format
/// parses is a gap naming the declaration. Declared, the window is the
/// target's, the reading is named in a note, and it needs no review: the
/// reviewed `.tdy.sql` is the authorisation.
fn dated<F>(
    ctx: &Ctx<'_>,
    want: &ArrowType,
    four: &[&'static str],
    two: &[&'static str],
    make: F,
) -> Result<(DType, ValueParsing, Option<String>), Gap>
where
    F: Fn(&str) -> DType,
{
    // Declared layouts replace the ones tried unasked: the reviewed target
    // says how the column is written, and nothing else is read.
    if !ctx.formats.is_empty() {
        let declared: Vec<&str> = ctx.formats.iter().map(String::as_str).collect();
        return match pick_format(ctx, &declared, &make) {
            Ok((d, p, _)) => {
                let read = match &d {
                    DType::Date { format } | DType::Timestamp { format, .. } => format.clone(),
                    _ => String::new(),
                };
                let mut note = format!("`{}`: read as {read:?}, the format the target declares", ctx.column);
                if let (true, Some(pivot)) = (read.contains("%y"), ctx.year_pivot) {
                    let (from, to) = (1900 + i32::from(pivot), 1999 + i32::from(pivot));
                    note.push_str(&format!("; two-digit years are read as {from}–{to} (year_pivot {pivot})"));
                }
                Ok((d, p, Some(note)))
            }
            Err(Gap::Untypable { column, source, why, .. }) => {
                let known = four
                    .iter()
                    .chain(ctx.year_pivot.map(|_| two).unwrap_or(&[]))
                    .find(|f| check_one(ctx, make(f), parse_for(ctx, f)).is_ok());
                let listed = declared.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>().join(", ");
                let hint = match known {
                    Some(f) => format!(
                        "; these values read as {f:?} — if the column is written that way here, \
                         add format = '{f}' to its OPTIONS"
                    ),
                    None => String::new(),
                };
                let why = format!(
                    "{why}\n    the target declares format = {listed} for `{column}`, and a \
                     declared format is the only reading tried{hint}"
                );
                Err(Gap::Untypable { column, source, want: render(want), why })
            }
            Err(other) => Err(other),
        };
    }
    let Some(pivot) = ctx.year_pivot else {
        return pick_format(ctx, four, &make).map_err(|g| match g {
            Gap::Untypable { column, source, why, .. } => {
                let want = render(want);
                let why = if two_digit_years(ctx, two, &make) {
                    format!(
                        "{why}\n    these values carry two-digit years, whose century no value \
                         states; declare the window by adding `year_pivot = '…'` to the OPTIONS \
                         of `{column}`"
                    )
                } else {
                    format!("{why}{}", layout_hint(&column))
                };
                Gap::Untypable { column, source, want, why }
            }
            other => other,
        });
    };
    let formats: Vec<&'static str> = four.iter().chain(two).copied().collect();
    let (d, p, note) = pick_format(ctx, &formats, &make).map_err(|g| match g {
        Gap::Untypable { column, source, why, .. } => {
            let why = format!("{why}{}", layout_hint(&column));
            Gap::Untypable { column, source, want: render(want), why }
        }
        other => other,
    })?;
    if crate::spec::two_digit_year_window(&ColumnSpec {
        name: ctx.column.to_string(),
        source: None,
        dtype: d.clone(),
        nullable: ctx.nullable,
        parse: p.clone(),
        pointer: None,
    })
    .is_some()
    {
        let (from, to) = (1900 + i32::from(pivot), 1999 + i32::from(pivot));
        let n = format!(
            "`{}`: two-digit years are read as {from}–{to} (year_pivot {pivot}), as the target \
             declares",
            ctx.column
        );
        let note = match note {
            Some(o) => format!("{o}; {n}"),
            None => n,
        };
        return Ok((d, p, Some(note)));
    }
    Ok((d, p, note))
}

/// What a date column no layout reads is told: the layouts tried are a
/// fixed list, and the target can name another.
fn layout_hint(column: &str) -> String {
    format!(
        "\n    tdy tries a fixed list of date layouts; if these values are written in another, \
         declare it by adding `format = '…'` (strftime, e.g. '%d %B %Y') to the OPTIONS of `{column}`"
    )
}

/// Does `spec` read a date column with a layout the planner would not have
/// tried — neither one of its own nor one the target declares for the
/// column? Only a declaration since retracted leaves such a plan.
pub(crate) fn undeclared_format(spec: &ParseSpec, target: &Target) -> bool {
    spec.columns.iter().any(|c| {
        let (format, own): (&str, [&[&str]; 2]) = match &c.dtype {
            DType::Date { format } => (format, [sniff::DATE_FORMATS, DATE_FORMATS_2Y]),
            DType::Timestamp { format, .. } => (format, [sniff::TS_FORMATS, TS_FORMATS_2Y]),
            _ => return false,
        };
        format != "%s"
            && !own.iter().any(|l| l.contains(&format))
            && !target.columns.iter().any(|tc| tc.name == c.name && tc.formats.iter().any(|f| f == format))
    })
}

/// Would a two-digit-year format read every value (under chrono's window)?
/// Only asked to name the declaration in a gap; never to bind.
fn two_digit_years<F>(ctx: &Ctx<'_>, two: &[&'static str], make: &F) -> bool
where
    F: Fn(&str) -> DType,
{
    ctx.values.iter().any(|v| !sniff::is_na(v))
        && two.iter().any(|f| check_one(ctx, make(f), ctx.base.clone()).is_ok())
}

/// The parse options a format is checked and bound with: a `%y` format
/// carries the declared century window, any other none (`validate()` refuses
/// a `year_pivot` beside a format with no `%y` to apply it to).
fn parse_for(ctx: &Ctx<'_>, f: &str) -> ValueParsing {
    match ctx.year_pivot {
        Some(p) if f.contains("%y") => ValueParsing { year_pivot: Some(p), ..ctx.base.clone() },
        _ => ctx.base.clone(),
    }
}

/// Choose a strftime format, refusing when more than one reading is possible.
///
/// The ambiguity test is exact: every format that parses the whole probe is
/// applied, and they are only ambiguous if two of them **disagree about a
/// value in this file**. `%d.%m.%Y` and `%m.%d.%Y` are a gap on a file
/// containing `03.04.2025`, and are not a gap on one where every day-of-month
/// is over twelve — because there, they mean the same thing.
fn pick_format<'f, F>(
    ctx: &Ctx<'_>,
    formats: &[&'f str],
    make: &F,
) -> Result<(DType, ValueParsing, Option<String>), Gap>
where
    F: Fn(&str) -> DType,
{
    let (column, source, values) = (ctx.column, ctx.source, ctx.values);
    let nullable = ctx.nullable;
    let date_order = ctx.date_order;
    let mut ok: Vec<(&'f str, ArrayRef)> = Vec::new();
    let mut last_err = String::new();
    for f in formats {
        let col = ColumnSpec {
            name: column.to_string(),
            source: None,
            dtype: make(f),
            nullable,
            parse: parse_for(ctx, f),
            pointer: None,
        };
        match engine::build_column_at(&col, values, 0) {
            Ok((_, arr)) => ok.push((f, arr)),
            Err(e) => last_err = format!("{e:#}"),
        }
    }

    let Some((first, first_arr)) = ok.first().cloned() else {
        return Err(Gap::Untypable {
            column: column.to_string(),
            source: source.to_string(),
            want: "a date/time".into(),
            why: if last_err.is_empty() {
                "no format tdy knows parses these values".into()
            } else {
                last_err
            },
        });
    };

    // Only formats that DISAGREE with the winner are ambiguous. Two spellings
    // that produce the same array on this file mean the same thing here,
    // whatever they might mean on some other file.
    let disagreeing: Vec<&'f str> = ok
        .iter()
        .skip(1)
        .filter(|(_, arr)| arr.as_ref() != first_arr.as_ref())
        .map(|(f, _)| *f)
        .collect();

    if disagreeing.is_empty() {
        return Ok((make(first), parse_for(ctx, first), None));
    }

    // There is a real conflict. A declared `date_order` is a human saying
    // which convention their exports use, so it *resolves* the conflict — it
    // does not pre-prune the candidate list. Pruning threw away `%Y-%m-%d` on
    // a dataset declared 'dmy', even though an ISO date cannot be confused
    // with a day-first one and no choice was ever needed.
    if let Some(order) = date_order {
        let matching: Vec<&'f str> = std::iter::once(first)
            .chain(disagreeing.iter().copied())
            .filter(|f| field_order(f) == Some(order))
            .collect();
        if matching.len() == 1 {
            return Ok((make(matching[0]), parse_for(ctx, matching[0]), None));
        }
    }

    let example = values
        .iter()
        .find(|v| !sniff::is_na(v))
        .map(|v| format!("e.g. {v:?} means two different dates under them"))
        .unwrap_or_default();
    let mut formats = vec![first.to_string()];
    formats.extend(disagreeing.iter().map(|f| f.to_string()));
    Err(Gap::AmbiguousFormat {
        column: column.to_string(),
        source: source.to_string(),
        formats,
        example,
    })
}

/// Build one candidate and report whether the executor accepts it.
fn check_one(
    ctx: &Ctx<'_>,
    dtype: DType,
    parse: ValueParsing,
) -> Result<(DType, ValueParsing), String> {
    let col = ColumnSpec {
        name: ctx.column.to_string(),
        source: None,
        dtype: dtype.clone(),
        nullable: ctx.nullable,
        parse: parse.clone(),
        pointer: None,
    };
    match engine::build_column_at(&col, ctx.values, 0) {
        Ok(_) => Ok((dtype, parse)),
        Err(e) => Err(format!("{e:#}")),
    }
}

fn first_ok(
    ctx: &Ctx<'_>,
    dtype: DType,
    candidates: Vec<ValueParsing>,
) -> Result<(DType, ValueParsing, Option<String>), String> {
    let mut last = String::new();
    for parse in candidates {
        match check_one(ctx, dtype.clone(), parse) {
            Ok((d, p)) => return Ok((d, p, None)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame whose header is `header` over body columns typed `types`.
    fn framed(header: &[&str], types: &[DType]) -> ParseSpec {
        ParseSpec {
            extraction: Extraction::Delimited {
                delimiter: ';',
                quote: Some('"'),
                escape: None,
                encoding: None,
                comment: None,
                ragged: crate::spec::RaggedPolicy::PadNulls,
                region: None,
            },
            transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
            columns: header
                .iter()
                .zip(types)
                .map(|(h, t)| ColumnSpec {
                    name: h.to_lowercase(),
                    source: Some((*h).to_string()),
                    dtype: t.clone(),
                    nullable: true,
                    parse: ValueParsing::default(),
                    pointer: None,
                })
                .collect(),
            confidence: None,
            notes: vec![],
        }
    }

    /// A promoted header is plausible unless one of its cells is a number
    /// heading a numeric column: then it is a data row the sniffer read as
    /// labels. Used only to decide whether a whole-file read is asked about.
    #[test]
    fn a_number_over_a_numeric_column_is_not_a_plausible_header() {
        use DType::*;
        let alabama = framed(&["Alabama", "88165", "0", "n/a", "n/a"], &[Utf8, Int64, Int64, Float64, Float64]);
        assert!(!header_is_plausible(&alabama));
        let name_city = framed(&["Name", "City"], &[Utf8, Utf8]);
        assert!(header_is_plausible(&name_city));
        let years = framed(&["STATE", "2008", "2009"], &[Utf8, Int64, Int64]);
        assert!(!header_is_plausible(&years), "a year header over numbers reads as data by this test");
        let years_text = framed(&["STATE", "2008"], &[Utf8, Utf8]);
        assert!(header_is_plausible(&years_text), "a number over text is a label");
    }

    /// A sheet region's `range` is built from the used range's own column
    /// index, so the base-26 carry has to be right at the boundaries: 25 is
    /// `Z`, 26 is `AA` (there is no zero digit), 51 is `AZ`, 52 is `BA`. A
    /// carry off by one would address a neighbouring column and read a
    /// plausible wrong block.
    #[test]
    fn a_column_index_becomes_its_a1_letters() {
        for (idx, want) in [
            (0, "A"),
            (1, "B"),
            (25, "Z"),
            (26, "AA"),
            (27, "AB"),
            (51, "AZ"),
            (52, "BA"),
            (701, "ZZ"),
            (702, "AAA"),
        ] {
            assert_eq!(crate::spec::col_letter(idx), want, "column index {idx}");
        }
    }

    /// `region_read_hint` must decide by the file's declared format, never by
    /// asking calamine whether it happens to parse as a workbook. These bytes
    /// ARE a real single-sheet workbook (sheet "Data") — the old
    /// implementation, which opened every file through the workbook opener
    /// regardless of extension, would have found that sheet and answered
    /// `Some(Some("Data"))`. Named `fake.csv`, it must be read as a text
    /// file: no text-file extension should ever reach calamine.
    #[test]
    fn region_read_hint_trusts_the_format_guess_not_calamine() {
        let dir = tempfile::TempDir::new().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join("regions_three.xlsx");
        let fake = dir.path().join("fake.csv");
        std::fs::copy(&src, &fake).unwrap();
        let any = Target::parse("CREATE TABLE t (a TEXT) WITH (files = '*')").unwrap();
        assert_eq!(region_read_hint(&fake, None, &any, Limits::default()), Some(None));
        // A blank line inside pretty-printed JSON is not a table boundary:
        // no region discovery runs over a JSON document at all.
        let json = dir.path().join("doc.json");
        std::fs::write(&json, "{\n  \"a\": 1,\n\n  \"b\": 2\n}\n").unwrap();
        assert_eq!(region_read_hint(&json, None, &any, Limits::default()), None);
        // The real extension is unaffected.
        assert_eq!(region_read_hint(&src, None, &any, Limits::default()), Some(Some("Data".to_string())));
    }

    /// The step goes directly after the framing, ahead of a row step the
    /// frame carries. A `fill_down` on a value column (a model's frame may
    /// hold one) fills the cells beside a label: placed after it, the step
    /// would find `Women` beside a number, a record of the men's section.
    #[test]
    fn section_labels_go_before_the_frames_row_steps() {
        let d = tempfile::TempDir::new().unwrap();
        let f = d.path().join("a.csv");
        std::fs::write(&f, "Industry;N\nMen;\nFarming;6\nWomen;\nFarming;4\n").unwrap();
        let mut draft = framed(&["Industry", "N"], &[DType::Utf8, DType::Int64]);
        draft.transforms.push(Transform::FillDown {
            columns: vec!["N".into()],
            direction: crate::spec::FillDirection::Down,
        });
        let target = Target::parse(
            "CREATE TABLE t (sex TEXT NOT NULL OPTIONS(from = 'section_labels', pattern = '^(Men|Women)$'), \
             industry TEXT NOT NULL, n BIGINT NOT NULL) WITH (files = '*.csv')",
        )
        .unwrap();
        let fitted = fit_one_frame(&f, &target, Limits::default(), draft, Rigour::Full).unwrap();
        assert!(
            matches!(&fitted.spec.transforms[..], [Transform::PromoteHeader { .. }, Transform::SectionLabels { .. }, Transform::FillDown { .. }]),
            "{:?}",
            fitted.spec.transforms
        );
        let batch = engine::execute(&fitted.spec, &f, Limits::default()).unwrap();
        assert_eq!(batch.num_rows(), 2);
        let sex = batch.column(0).as_any().downcast_ref::<datafusion::arrow::array::StringArray>().unwrap();
        assert_eq!((sex.value(0), sex.value(1)), ("Men", "Women"));
    }
}
