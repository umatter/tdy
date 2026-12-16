//! Proving a spec lands on a declared target, before reading a byte.
//!
//! This is the gate the current design does not have. `check_spec` proves
//! "this spec parses the head of this file" — a spec that parses the file into
//! entirely the wrong columns passes it, is written to disk, and is queried.
//! With a target declared, a much stronger and much cheaper thing is provable:
//!
//! > this spec produces **exactly** these columns, with exactly these types and
//! > nullabilities, for every row it will ever emit, on both executors.
//!
//! It is cheap because [`crate::engine::schema_of`] is a pure function of
//! `spec.columns` — it builds every column over *zero* rows, so it opens no
//! file and its answer is the schema of every batch the spec can produce. The
//! comparison is then field-for-field equality, in microseconds, with no I/O.
//!
//! # What this does not prove
//!
//! Shape, not values. A per-row parse failure, a grouping violation, a
//! two-digit `%Y`, a null arriving in a NOT NULL column — none of those are
//! visible here, and all of them are caught per row, loudly, naming the row, at
//! execution. Letting "conforms" sound like a whole-file guarantee would be a
//! new way to be quietly wrong, so every caller says which half it proved.

use datafusion::arrow::datatypes::{DataType as ArrowType, Schema};

use crate::spec::ParseSpec;
use crate::target::Target;

/// One reason a spec does not land on a target.
///
/// Deliberately a list rather than a bool: a user fixing a twelve-file dataset
/// wants every problem in one pass, and "does not conform" is not an
/// actionable sentence.
#[derive(Debug, Clone, PartialEq)]
pub enum Mismatch {
    /// The target declares a column the spec does not produce.
    Missing { column: String, dtype: ArrowType },
    /// The spec produces a column the target does not declare.
    Extra { column: String, dtype: ArrowType },
    /// Both have the column, with different types.
    Type { column: String, want: ArrowType, got: ArrowType },
    /// Both have the column with the same type, but disagree on nullability.
    Nullability { column: String, want: bool, got: bool },
    /// Both declare the same set of columns, in different orders.
    Order { column: String, want: usize, got: usize },
    /// The spec's own type could not be built, so it produces no schema to
    /// compare. Carries the real reason rather than inventing a comparison.
    Underivable { column: String, reason: String },
    /// The target declares how the column is read (`epoch`) and the spec
    /// reads it another way. Same Arrow type, different values: a declared
    /// reading that is not enforced is the one thing a target must not be.
    Reading { column: String, declared: String, got: Option<String> },
    /// The target declares a wide reading and the spec's unpivot takes a
    /// column that declaration does not make a key.
    Wide { column: String, why: String },
    /// The target declares where inside a JSON value the column lives
    /// (`pointer`) and the spec reads it from somewhere else, or from the
    /// value whole. Same Arrow type, different values — enforced, as `epoch`.
    Pointer { column: String, declared: String, got: Option<String> },
    /// The target declares which sheet of a workbook holds the table
    /// (`sheet`) and the spec reads another, or names none.
    Sheet { declared: String, got: Option<String> },
    /// The target declares which cells of a workbook hold its tables
    /// (`ranges`) and the spec reads others, or another table's: `declared`
    /// is what this member's spec has to read.
    Range { declared: String, got: Option<String> },
    /// The target declares how many rows a member's header spans
    /// (`header_rows`) and the spec promotes another number, or none.
    HeaderRows { declared: u32, got: Option<u32> },
    /// The target declares what a text member is read as (`encoding`) and the
    /// spec reads its text as something else that no file states for itself,
    /// or leaves the encoding to a guess.
    Encoding { declared: String, got: Option<String> },
    /// The target declares what a member that is not a workbook is read as
    /// (`format`) and the spec reads the file as the other kind.
    FileFormat { declared: &'static str, got: &'static str },
    /// The target declares the layouts a date column is written in
    /// (`format`) and the spec reads the column with another.
    Format { column: String, declared: Vec<String>, got: Option<String> },
    /// The target declares that a column is the member's name
    /// (`from = 'file_name'` …) and the spec does not make it so.
    Source { column: String, declared: String },
    /// The target declares which column the file's section labels are
    /// (`from = 'section_labels'`) and the spec reads section labels another
    /// way: into another column, or under another pattern.
    Sections { column: String, declared: String },
    /// The target declares cells that mean "no value" in a column
    /// (`na_values`) and the spec reads the column without some of them — as
    /// values, where the column is text.
    NaValues { column: String, missing: Vec<String> },
    /// The target and the spec disagree on whether a text column's cells are
    /// read untrimmed (`whitespace = 'keep'` / `keep_whitespace`). Either way
    /// the values differ, so it is enforced in both directions.
    Whitespace { column: String, declared: bool },
}

impl Mismatch {
    /// The sentence a user reads. Says what is wrong and, where there is one,
    /// the edit that fixes it.
    pub fn message(&self) -> String {
        match self {
            Mismatch::Missing { column, dtype } => format!(
                "`{column}`: the target declares it ({}), the spec does not produce it",
                render(dtype)
            ),
            Mismatch::Extra { column, dtype } => format!(
                "`{column}`: the spec produces it ({}), the target does not declare it. \
                 A target is a contract, so an undeclared column is dropped rather than \
                 added — remove it from the spec's `columns`, or declare it.",
                render(dtype)
            ),
            Mismatch::Type { column, want, got } => format!(
                "`{column}`: the target declares {}, the spec produces {}",
                render(want),
                render(got)
            ),
            Mismatch::Nullability { column, want, got } => {
                let (w, g) = (nn(*want), nn(*got));
                format!("`{column}`: the target declares {w}, the spec is {g}")
            }
            Mismatch::Underivable { column, reason } => format!(
                "`{column}`: the spec's own type cannot be built, so it produces no schema \
                 to compare — {reason}"
            ),
            Mismatch::Wide { column, why } => format!(
                "`{column}`: the target declares a wide reading (from = 'header'), and {why}. \
                 A declared reading is enforced, not advised: unpivot only the declared keys, \
                 or change the declaration"
            ),
            Mismatch::Reading { column, declared, got } => format!(
                "`{column}`: the target declares epoch = '{declared}', the spec reads it {}. \
                 A declared reading is enforced, not advised: read the column with epoch = \
                 '{declared}', or change the declaration",
                match got {
                    Some(g) => format!("with epoch = '{g}'"),
                    None => "with no epoch".to_string(),
                }
            ),
            Mismatch::Whitespace { column, declared: true } => format!(
                "`{column}`: the target declares whitespace = 'keep' and the spec trims the \
                 column's cells. A declared reading is enforced: set `keep_whitespace = true` \
                 on the column's parse, or change the declaration"
            ),
            Mismatch::Whitespace { column, declared: false } => format!(
                "`{column}`: the spec reads the column's cells untrimmed (keep_whitespace) and \
                 the target does not declare it. Declare whitespace = 'keep' on the column, or \
                 remove `keep_whitespace` from the spec"
            ),
            Mismatch::NaValues { column, missing } => format!(
                "`{column}`: the target declares na_values the spec does not read as NULL \
                 ({}). A declared reading is enforced, not advised: add them to the column's \
                 na_values, or change the declaration",
                missing.iter().map(|m| format!("{m:?}")).collect::<Vec<_>>().join(", ")
            ),
            Mismatch::FileFormat { declared, got } => format!(
                "the target declares format = '{declared}', the spec reads the file as {got}. \
                 A declared reading is enforced, not advised: read the file as {declared}, \
                 or change the declaration"
            ),
            Mismatch::Source { column, declared } => format!(
                "`{column}`: the target declares {declared}, and the spec does not make the \
                 column that way. A declared reading is enforced, not advised: add the \
                 column with a `source_name` transform of that part and pattern, or change \
                 the declaration"
            ),
            Mismatch::Sections { column, declared } => format!(
                "`{column}`: the target declares {declared}, and the spec's `section_labels` \
                 step does not read the labels that way. A declared reading is enforced, not \
                 advised: read them into `{column}` under that pattern, or change the \
                 declaration"
            ),
            Mismatch::Format { column, declared, got } => format!(
                "`{column}`: the target declares format = {}, the spec reads it {}. A declared \
                 reading is enforced, not advised: read the column with a declared format, or \
                 add this one to the declaration",
                declared.iter().map(|f| format!("'{f}'")).collect::<Vec<_>>().join(", "),
                match got {
                    Some(g) => format!("with format = {g:?}"),
                    None => "as no date".to_string(),
                }
            ),
            Mismatch::Encoding { declared, got } => format!(
                "the target declares encoding = '{declared}', the spec {}. A declared \
                 reading is enforced, not advised: set encoding = \"{declared}\" in the \
                 spec (or \"utf-8\" for a file that is valid UTF-8), or change the declaration",
                match got {
                    Some(g) => format!("reads the text as {g}"),
                    None => "leaves the encoding to a guess".to_string(),
                }
            ),
            Mismatch::Sheet { declared, got } => format!(
                "the target declares sheet = '{declared}', the spec reads {}. A declared \
                 reading is enforced, not advised: read that sheet (sheet_name = \"{declared}\"), \
                 or change the declaration",
                match got {
                    Some(g) => format!("sheet {g:?}"),
                    None => "a sheet it does not name".to_string(),
                }
            ),
            Mismatch::Range { declared, got } => format!(
                "the target declares ranges, of which this member is {declared}; the spec reads \
                 {}. A declared reading is enforced, not advised: read the declared cells \
                 (range, and region_ordinal for its place in the list), or change the declaration",
                match got {
                    Some(g) => g.clone(),
                    None => "the whole sheet".to_string(),
                }
            ),
            Mismatch::HeaderRows { declared, got } => format!(
                "the target declares header_rows = '{declared}', the spec {}. A declared \
                 reading is enforced, not advised: read the header from {declared} rows \
                 (promote_header rows = {declared}), or change the declaration",
                match got {
                    Some(g) => format!("promotes a header of {g} row(s)"),
                    None => "promotes no header".to_string(),
                }
            ),
            Mismatch::Pointer { column, declared, got } => format!(
                "`{column}`: the target declares pointer = '{declared}', the spec reads {}. \
                 A declared pointer is enforced, not advised: read the column with pointer = \
                 '{declared}', or change the declaration",
                match got {
                    Some(g) => format!("pointer = '{g}'"),
                    None => "the whole value, with no pointer".to_string(),
                }
            ),
            Mismatch::Order { column, want, got } => format!(
                "`{column}`: the target puts it at position {}, the spec at {}. \
                 Column order is part of the contract, because `SELECT *` and a Parquet \
                 write both depend on it.",
                want + 1,
                got + 1
            ),
        }
    }
}

fn nn(nullable: bool) -> &'static str {
    if nullable {
        "nullable"
    } else {
        "NOT NULL"
    }
}

/// Arrow's Display is not what a user wrote, so say it back in their language.
fn render(t: &ArrowType) -> String {
    match t {
        ArrowType::Utf8 => "TEXT".into(),
        ArrowType::Boolean => "BOOLEAN".into(),
        ArrowType::Int64 => "BIGINT".into(),
        ArrowType::Float64 => "DOUBLE".into(),
        ArrowType::Decimal128(p, s) => format!("DECIMAL({p},{s})"),
        ArrowType::Date32 => "DATE".into(),
        ArrowType::Timestamp(_, None) => "TIMESTAMP".into(),
        ArrowType::Timestamp(_, Some(tz)) => format!("TIMESTAMP (offset {tz})"),
        other => format!("{other}"),
    }
}

/// Does this spec produce exactly this target?
///
/// Returns every disagreement, not the first.
pub fn conforms(spec: &ParseSpec, target: &Target) -> Result<(), Vec<Mismatch>> {
    let produced = match crate::engine::schema_of(spec) {
        Ok(s) => s,
        // A spec whose own types cannot be built produces no schema, so there
        // is nothing to compare. Report *that*, with the reason the engine
        // gave — which already names the offending column. Synthesising a
        // Missing per spec column, as this first did, printed "the target
        // declares it" about columns the target may never have mentioned, and
        // threw away the only sentence that said what was actually wrong.
        Err(e) => {
            let reason = format!("{e:#}");
            let column = spec
                .columns
                .iter()
                .map(|c| c.name.as_str())
                .find(|n| reason.contains(*n))
                .unwrap_or("?")
                .to_string();
            return Err(vec![Mismatch::Underivable { column, reason }]);
        }
    };
    let mut out = compare(&produced, &target.arrow_schema()).err().unwrap_or_default();
    out.extend(readings(spec, target));
    if out.is_empty() {
        Ok(())
    } else {
        Err(out)
    }
}

/// Where a target column declares an `epoch` or a `pointer`, the spec column
/// of that name must read it exactly so. Still no I/O: both are declarations.
fn readings(spec: &ParseSpec, target: &Target) -> Vec<Mismatch> {
    let mut out = epochs(spec, target);
    if let (Some(declared), crate::spec::Extraction::Excel { sheet_name, .. }) = (&target.sheet, &spec.extraction) {
        if sheet_name.as_ref() != Some(declared) {
            out.push(Mismatch::Sheet { declared: declared.clone(), got: sheet_name.clone() });
        }
    }
    // Which cells, and which of the declared tables they are: the ordinal is
    // the member's place in the list, so a spec holding another member's
    // range under its own ordinal is one table read twice.
    if let (false, crate::spec::Extraction::Excel { range, region_ordinal, .. }) =
        (target.ranges.is_empty(), &spec.extraction)
    {
        let at = match region_ordinal {
            Some(o) => Some(*o as usize),
            None => (target.ranges.len() == 1).then_some(1),
        };
        let want = at.and_then(|o| target.ranges.get(o.checked_sub(1)?));
        let read = range.as_deref().map(|r| {
            crate::spec::parse_a1_range(r).map(crate::spec::a1_text).unwrap_or_else(|_| r.to_string())
        });
        if want.is_none() || want != read.as_ref() {
            out.push(Mismatch::Range {
                declared: match (want, at) {
                    (Some(w), Some(o)) => format!("number {o}, {w}"),
                    _ => format!("one of {}", target.ranges.join(", ")),
                },
                got: read.map(|r| match region_ordinal {
                    Some(o) => format!("{r} as number {o}"),
                    None => r,
                }),
            });
        }
    }
    // How many rows are header is which rows are records. A JSON member, a
    // log or a fixed-width report has no header rows to count.
    if let (
        Some(declared),
        crate::spec::Extraction::Delimited { .. } | crate::spec::Extraction::Excel { .. },
    ) = (target.header_rows, &spec.extraction)
    {
        let got = spec.transforms.iter().find_map(|t| match t {
            crate::spec::Transform::PromoteHeader { rows, .. } => Some(*rows),
            _ => None,
        });
        if got != Some(declared) {
            out.push(Mismatch::HeaderRows { declared, got });
        }
    }
    if let (
        Some(declared),
        crate::spec::Extraction::Delimited { encoding, .. }
        | crate::spec::Extraction::FixedWidth { encoding, .. }
        | crate::spec::Extraction::Lines { encoding, .. },
    ) = (&target.encoding, &spec.extraction)
    {
        // UTF-8 and UTF-16 are what a file can state for itself, and the
        // declaration leaves those alone; which of them a member is, only
        // its bytes say, and this check reads none.
        use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};
        let label = |l: &str| Encoding::for_label(l.as_bytes());
        let ok = encoding.as_deref().and_then(label).is_some_and(|e| {
            Some(e) == label(declared) || [UTF_8, UTF_16LE, UTF_16BE].contains(&e)
        });
        if !ok {
            out.push(Mismatch::Encoding { declared: declared.clone(), got: encoding.clone() });
        }
    }
    if let Some(declared) = target.format {
        use crate::spec::Extraction as E;
        let got = match &spec.extraction {
            E::Excel { .. } => None,
            E::Json { .. } => Some(crate::target::FileFormat::Json),
            _ => Some(crate::target::FileFormat::Delimited),
        };
        if let Some(got) = got.filter(|g| *g != declared) {
            let got = if got == crate::target::FileFormat::Json { "JSON" } else { "rows of text" };
            out.push(Mismatch::FileFormat { declared: declared.label(), got });
        }
    }
    out.extend(target.columns.iter().filter(|tc| !tc.formats.is_empty()).filter_map(|tc| {
        let c = spec.columns.iter().find(|c| c.name == tc.name)?;
        // Null-filled under `if_missing = 'null'`: no value is read.
        let null_fill = spec.transforms.iter().any(|t| {
            matches!(t, crate::spec::Transform::Constant { name, value } if name == c.source_name() && value.is_empty())
        });
        let got = match &c.dtype {
            crate::spec::DType::Date { format } | crate::spec::DType::Timestamp { format, .. } => Some(format.clone()),
            _ => None,
        };
        (!null_fill && !got.as_ref().is_some_and(|g| tc.formats.contains(g))).then(|| Mismatch::Format {
            column: tc.name.clone(),
            declared: tc.formats.clone(),
            got,
        })
    }));
    out.extend(target.columns.iter().filter_map(|tc| {
        let declared = tc.source.as_ref()?;
        let c = spec.columns.iter().find(|c| c.name == tc.name)?;
        let made = spec.transforms.iter().any(|t| {
            matches!(t, crate::spec::Transform::SourceName { name, from, pattern }
                if name == c.source_name() && *from == declared.part && *pattern == declared.pattern)
        });
        (!made).then(|| Mismatch::Source { column: tc.name.clone(), declared: declared.declared() })
    }));
    // A member that holds the column binds it by name and has no such step;
    // one that reads its labels reads them as declared.
    if let Some(tc) = target.sections() {
        let declared = tc.sections.as_ref().expect("a section_labels column");
        let astray = spec.transforms.iter().any(|t| match t {
            crate::spec::Transform::SectionLabels { into, pattern, .. } => {
                *pattern != declared.pattern
                    || !spec.columns.iter().any(|c| c.name == tc.name && c.source_name() == into)
            }
            _ => false,
        });
        if astray {
            out.push(Mismatch::Sections { column: tc.name.clone(), declared: declared.declared() });
        }
    }
    out.extend(
        crate::fit::wide_contradiction(spec, target)
            .map(|(column, why)| Mismatch::Wide { column, why }),
    );
    out.extend(target.columns.iter().filter(|tc| !tc.na_values.is_empty()).filter_map(|tc| {
        let c = spec.columns.iter().find(|c| c.name == tc.name)?;
        let missing: Vec<String> = tc
            .na_values
            .iter()
            .filter(|d| !c.parse.na_values.iter().any(|n| n.eq_ignore_ascii_case(d)))
            .cloned()
            .collect();
        (!missing.is_empty()).then(|| Mismatch::NaValues { column: tc.name.clone(), missing })
    }));
    out.extend(target.columns.iter().filter_map(|tc| {
        let c = spec.columns.iter().find(|c| c.name == tc.name)?;
        (c.parse.keep_whitespace != tc.keep_whitespace)
            .then(|| Mismatch::Whitespace { column: tc.name.clone(), declared: tc.keep_whitespace })
    }));
    out.extend(target.columns.iter().filter_map(|tc| {
        let declared = tc.pointer.as_ref()?;
        let c = spec.columns.iter().find(|c| c.name == tc.name)?;
        // A column a member lacks, null-filled under `if_missing = 'null'`,
        // reads no value at all, so there is nothing for a pointer to open.
        let null_fill = spec.transforms.iter().any(|t| {
            matches!(t, crate::spec::Transform::Constant { name, value } if name == c.source_name() && value.is_empty())
        });
        (!null_fill && c.pointer.as_ref() != Some(declared)).then(|| Mismatch::Pointer {
            column: tc.name.clone(),
            declared: declared.clone(),
            got: c.pointer.clone(),
        })
    }));
    out
}

fn epochs(spec: &ParseSpec, target: &Target) -> Vec<Mismatch> {
    let name = |u: crate::spec::EpochUnit| {
        serde_json::to_value(u).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    };
    target
        .columns
        .iter()
        .filter_map(|tc| Some((tc, tc.epoch?)))
        .filter_map(|(tc, declared)| {
            let c = spec.columns.iter().find(|c| c.name == tc.name)?;
            let got = crate::spec::effective_epoch(c);
            (got != Some(declared)).then(|| Mismatch::Reading {
                column: tc.name.clone(),
                declared: name(declared),
                got: got.map(name),
            })
        })
        .collect()
}

/// Field-for-field comparison of two schemas, as the contract defines it.
pub fn compare(produced: &Schema, wanted: &Schema) -> Result<(), Vec<Mismatch>> {
    let mut out = Vec::new();

    // Position is only worth comparing once both sides agree on *which*
    // columns exist. A missing column shifts every column after it, and
    // reporting each of those shifts would turn one fix into a wall of
    // consequences — the same reason a type mismatch does not also report
    // nullability below.
    let same_columns = produced.fields().len() == wanted.fields().len()
        && wanted
            .fields()
            .iter()
            .all(|w| produced.fields().iter().any(|g| g.name() == w.name()));

    for (want_i, want) in wanted.fields().iter().enumerate() {
        match produced.fields().iter().position(|g| g.name() == want.name()) {
            None => out.push(Mismatch::Missing {
                column: want.name().clone(),
                dtype: want.data_type().clone(),
            }),
            Some(got_i) => {
                let got = produced.field(got_i);
                if got.data_type() != want.data_type() {
                    out.push(Mismatch::Type {
                        column: want.name().clone(),
                        want: want.data_type().clone(),
                        got: got.data_type().clone(),
                    });
                } else if got.is_nullable() != want.is_nullable() {
                    // Only worth saying once the type agrees; otherwise a
                    // single wrong column produces two lines that read like
                    // two problems.
                    out.push(Mismatch::Nullability {
                        column: want.name().clone(),
                        want: want.is_nullable(),
                        got: got.is_nullable(),
                    });
                } else if same_columns && got_i != want_i {
                    out.push(Mismatch::Order {
                        column: want.name().clone(),
                        want: want_i,
                        got: got_i,
                    });
                }
            }
        }
    }

    for got in produced.fields() {
        if !wanted.fields().iter().any(|w| w.name() == got.name()) {
            out.push(Mismatch::Extra {
                column: got.name().clone(),
                dtype: got.data_type().clone(),
            });
        }
    }

    if out.is_empty() {
        Ok(())
    } else {
        Err(out)
    }
}

/// What `tdy check` reports about one sidecar.
///
/// Three-way rather than two-way, and that is not hedging. `sniff` hardcodes
/// `nullable: true` and gives money `decimal(38, s)`, so an ordinary sniffed
/// sidecar will differ from a hand-written target in ways that say nothing
/// about the file. Reporting "this was never fitted to a target" separately
/// from "this contradicts the target" is what makes the verdict useful on day
/// one instead of a wall of noise.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Produces the target exactly.
    Conforms,
    /// Was fitted to this target and no longer matches it.
    Contradicts(Vec<Mismatch>),
    /// Was never fitted to any target — a sniffed or hand-written spec that
    /// happens not to match. The mismatches are still reported, as guidance.
    Unfitted(Vec<Mismatch>),
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Verdict::Conforms => "CONFORMS",
            Verdict::Contradicts(_) => "CONTRADICTS",
            Verdict::Unfitted(_) => "UNFITTED",
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Verdict::Conforms)
    }

    pub fn mismatches(&self) -> &[Mismatch] {
        match self {
            Verdict::Conforms => &[],
            Verdict::Contradicts(m) | Verdict::Unfitted(m) => m,
        }
    }
}

/// Judge one spec against a target.
///
/// `fitted` says whether this spec was produced *for* this target — until
/// `tdy fit` exists nothing is, so every non-conforming spec is `Unfitted`.
pub fn judge(spec: &ParseSpec, target: &Target, fitted: bool) -> Verdict {
    match conforms(spec, target) {
        Ok(()) => Verdict::Conforms,
        Err(m) if fitted => Verdict::Contradicts(m),
        Err(m) => Verdict::Unfitted(m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{ColumnSpec, DType, Extraction, RaggedPolicy, Transform, ValueParsing};
    use crate::target::Target;

    fn col(name: &str, dtype: DType, nullable: bool) -> ColumnSpec {
        ColumnSpec {
            name: name.into(),
            source: None,
            dtype,
            nullable,
            parse: ValueParsing::default(),
            pointer: None,
        }
    }

    fn spec_of(columns: Vec<ColumnSpec>) -> ParseSpec {
        ParseSpec {
            extraction: Extraction::Delimited {
                delimiter: ',',
                quote: Some('"'),
                escape: None,
                encoding: None,
                comment: None,
                ragged: RaggedPolicy::PadNulls,
                region: None,
            },
            transforms: vec![Transform::PromoteHeader { rows: 1, join: " ".into() }],
            columns,
            confidence: Some(1.0),
            notes: vec![],
        }
    }

    fn target_of(sql: &str) -> Target {
        Target::parse(sql).unwrap_or_else(|e| panic!("{e:#}"))
    }

    const SALES: &str = "CREATE TABLE sales (
        month      DATE          NOT NULL,
        region     TEXT          NOT NULL,
        amount DECIMAL(14,2) NOT NULL
    ) WITH (files = 'x.csv')";

    fn conforming() -> Vec<ColumnSpec> {
        vec![
            col("month", DType::Date { format: "%d.%m.%Y".into() }, false),
            col("region", DType::Utf8, false),
            col("amount", DType::Decimal { precision: 14, scale: 2 }, false),
        ]
    }

    /// A declared `pointer` is enforced, not advised, exactly as `epoch` is:
    /// a hand-edited sidecar reading the column from another place inside
    /// the value lands the same Arrow type with different values.
    #[test]
    fn a_declared_pointer_is_enforced() {
        let t = target_of(
            "CREATE TABLE sales (
                month  DATE          NOT NULL,
                region TEXT          NOT NULL OPTIONS(matches = 'where', pointer = '/name'),
                amount DECIMAL(14,2) NOT NULL
            ) WITH (files = 'x.json')",
        );
        let with = |p: Option<&str>| {
            let mut cols = conforming();
            cols[1].source = Some("where".into());
            cols[1].pointer = p.map(String::from);
            spec_of(cols)
        };
        assert!(conforms(&with(Some("/name")), &t).is_ok());
        for got in [None, Some("/code")] {
            let errs = conforms(&with(got), &t).unwrap_err();
            assert_eq!(errs.len(), 1, "{errs:?}");
            let m = errs[0].message();
            assert!(m.contains("`region`") && m.contains("pointer = '/name'"), "{m}");
        }
    }

    #[test]
    fn a_spec_that_lands_on_the_target_conforms() {
        assert!(conforms(&spec_of(conforming()), &target_of(SALES)).is_ok());
    }

    /// The point of holding the target as an Arrow type: twelve files with
    /// twelve date formats all land on one DATE column.
    #[test]
    fn the_date_format_is_a_property_of_the_file_not_the_contract() {
        let t = target_of(SALES);
        for fmt in ["%d.%m.%Y", "%Y-%m-%d", "%m/%d/%Y", "%b %Y"] {
            let mut cols = conforming();
            cols[0].dtype = DType::Date { format: fmt.into() };
            assert!(
                conforms(&spec_of(cols), &t).is_ok(),
                "format {fmt} broke conformance, but it does not reach the Arrow schema"
            );
        }
    }

    /// One missing column is one problem. It shifts every column after it, and
    /// reporting each shift as well would turn one fix into a wall of
    /// consequences.
    #[test]
    fn a_missing_column_is_named_once_without_cascading_order_noise() {
        let mut cols = conforming();
        cols.remove(1);
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(matches!(&errs[0], Mismatch::Missing { column, .. } if column == "region"));
        assert!(errs[0].message().contains("does not produce it"));
    }

    #[test]
    fn an_undeclared_column_is_named_as_extra() {
        let mut cols = conforming();
        cols.push(col("kundennummer", DType::Int64, true));
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert_eq!(errs.len(), 1);
        assert!(matches!(&errs[0], Mismatch::Extra { column, .. } if column == "kundennummer"));
        assert!(errs[0].message().contains("contract"));
    }

    /// The failure this whole layer exists to catch: a spec that parses the
    /// file perfectly and produces money as a float.
    #[test]
    fn money_as_a_float_contradicts_a_decimal_target() {
        let mut cols = conforming();
        cols[2].dtype = DType::Float64;
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert_eq!(errs.len(), 1);
        let m = errs[0].message();
        assert!(m.contains("DECIMAL(14,2)") && m.contains("DOUBLE"), "{m}");
    }

    /// decimal(38,2) and decimal(14,2) are different Arrow types, and a
    /// sniffed sidecar produces the former for money.
    #[test]
    fn a_decimal_of_the_wrong_precision_does_not_conform() {
        let mut cols = conforming();
        cols[2].dtype = DType::Decimal { precision: 38, scale: 2 };
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert!(matches!(&errs[0], Mismatch::Type { column, .. } if column == "amount"));
    }

    #[test]
    fn nullability_is_part_of_the_contract() {
        let mut cols = conforming();
        cols[1].nullable = true;
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert_eq!(errs.len(), 1);
        let m = errs[0].message();
        assert!(m.contains("NOT NULL") && m.contains("nullable"), "{m}");
    }

    /// A wrong type and a wrong nullability on one column is one problem, not
    /// two: reporting both makes a single fix look like two.
    #[test]
    fn a_type_mismatch_does_not_also_report_nullability() {
        let mut cols = conforming();
        cols[2].dtype = DType::Float64;
        cols[2].nullable = true;
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(matches!(errs[0], Mismatch::Type { .. }));
    }

    /// Order matters because `SELECT *` and a Parquet write both depend on it.
    #[test]
    fn column_order_is_part_of_the_contract() {
        let mut cols = conforming();
        cols.swap(0, 1);
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        assert_eq!(errs.len(), 2, "both moved columns are reported: {errs:?}");
        assert!(errs.iter().all(|e| matches!(e, Mismatch::Order { .. })));
        assert!(errs[0].message().contains("position"));
    }

    #[test]
    fn every_disagreement_is_reported_not_just_the_first() {
        let cols = vec![
            col("month", DType::Utf8, true),
            col("was_ist_das", DType::Int64, true),
        ];
        let errs = conforms(&spec_of(cols), &target_of(SALES)).unwrap_err();
        // month: wrong type. region, amount: missing. was_ist_das: extra.
        assert_eq!(errs.len(), 4, "{errs:?}");
    }

    #[test]
    fn the_verdict_separates_never_fitted_from_contradicts() {
        let mut cols = conforming();
        cols[2].dtype = DType::Float64;
        let t = target_of(SALES);
        assert!(matches!(judge(&spec_of(cols.clone()), &t, false), Verdict::Unfitted(_)));
        assert!(matches!(judge(&spec_of(cols), &t, true), Verdict::Contradicts(_)));
        assert!(judge(&spec_of(conforming()), &t, true).is_ok());
    }

    /// The proof has to be about what the executor will really emit, not about
    /// a parallel reading of the spec. If these ever diverge the gate is
    /// worthless, so it is asserted rather than assumed.
    #[test]
    fn conformance_agrees_with_what_execution_actually_produces() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("s.csv");
        std::fs::write(&p, "month,region,amount\n31.01.2025,Ost,1234.50\n").unwrap();

        let spec = spec_of(conforming());
        let t = target_of(SALES);
        assert!(conforms(&spec, &t).is_ok(), "the gate says it does not conform");

        let batch = crate::provider::spec_to_batch(&spec, &p).expect("execute");
        assert_eq!(
            batch.schema().as_ref(),
            &t.arrow_schema(),
            "the gate and the executor disagree about what this spec produces"
        );
    }
}
