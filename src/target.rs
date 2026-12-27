//! The dataset you want, declared in SQL.
//!
//! Everything else in tdy describes a *source*: this file is the shape of a
//! file you have. A target is the opposite — the shape of the data you want,
//! written by hand, checked into git, and the only statement of intent in the
//! system.
//!
//! ```sql
//! CREATE TABLE sales (
//!   month        DATE           NOT NULL,
//!   region       TEXT           NOT NULL,
//!   amount   DECIMAL(14,2)  NOT NULL,
//!   discount_pct DOUBLE             NULL
//! )
//! WITH (
//!   files      = '2025-*.csv, 2025-*.xlsx',
//!   date_order = 'dmy'
//! );
//! ```
//!
//! It is real SQL, parsed by the same `sqlparser` DataFusion itself uses, so
//! the type vocabulary is SQL's and costs no dependency of its own. See
//! `docs/design/2026-08-30-target-schema.md` for why it is SQL rather than
//! another TOML file.
//!
//! # What a target may and may not say
//!
//! A target constrains exactly what reaches the Arrow schema: a name, a type,
//! a nullability. Nothing else, and the omissions are deliberate.
//!
//! **No strftime format.** A date format is a property of a *file* — twelve
//! monthly exports plausibly carry twelve of them — and it does not reach the
//! Arrow schema, so a target carrying one would be constraining something it
//! cannot check. Twelve formats land on one `DATE` column with no ceremony.
//! What replaces it, because "let the planner pick" is unacceptable when two
//! formats both parse, is the dataset-level `date_order` hint, which
//! constrains the planner's candidate set and nothing else.
//!
//! **No unit.** A unit label whose failure mode is silence is not a unit
//! system, it is a comment with a keyword — and `unit = 'CHF'` on a column no
//! file was ever checked against reads to a reviewer as a verified property.
//!
//! **A timezone, yes**, because that one *is* part of the Arrow type. The same
//! fixed-offset rule as a sidecar applies, enforced here as well: a target is
//! exactly where somebody will try to write `Europe/Zurich`, so the refusal has
//! to live in the parser rather than being discovered later.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result};
use datafusion::arrow::datatypes::{DataType as ArrowType, Field, Schema, TimeUnit};
use datafusion::sql::sqlparser::ast::{
    ColumnOption, DataType as SqlType, ExactNumberInfo, Expr, Ident, SqlOption, Statement, Value,
};
use datafusion::sql::sqlparser::dialect::GenericDialect;
use datafusion::sql::sqlparser::parser::Parser;

use crate::spec::parse_fixed_offset;

/// What one per-column `OPTIONS(...)` entry said.
enum ColOpt {
    Matches(Vec<String>),
    IfMissingNull,
    RoundHalfAway,
    YearPivot(u8),
    Epoch(crate::spec::EpochUnit),
    Pointer(String),
    From(Wide),
    Row(u32),
    Source(crate::spec::SourcePart),
    Sections,
    Pattern(String),
    Keys(Vec<String>),
    NaValues(Vec<String>),
    KeepWhitespace,
    Format(String),
}

/// A per-column `OPTIONS(...)` entry.
fn column_option(o: &SqlOption) -> std::result::Result<ColOpt, String> {
    let (key, value) = match o {
        SqlOption::KeyValue { key, value } => (key.value.to_ascii_lowercase(), value),
        other => return Err(format!("unsupported column option {other}; write `key = 'value'`")),
    };
    let text = literal_string(value)
        .ok_or_else(|| format!("column option `{key}` must be a quoted string"))?;
    match key.as_str() {
        "matches" => Ok(ColOpt::Matches(split_list(&text)?)),
        // Where inside the bound key's value the column's value lives. An
        // RFC 6901 pointer always starts with `/` here: the empty pointer
        // (the whole value) is what an undeclared pointer already means.
        "pointer" if text.starts_with('/') => Ok(ColOpt::Pointer(text)),
        "pointer" => Err(format!(
            "pointer = {text:?} must start with `/`: it is an RFC 6901 JSON Pointer into the \
             value of the key this column binds, e.g. '/nh/sellPrice/value'"
        )),
        "if_missing" => match text.to_ascii_lowercase().as_str() {
            // Only null. A default *value* would be data the file never
            // contained, invented at plan time, which is exactly the class of
            // step this tool gates behind a human; write it in the sidecar as
            // a `constant` transform instead, where review applies.
            "null" => Ok(ColOpt::IfMissingNull),
            other => Err(format!(
                "if_missing = {other:?} is not supported; the only declarable fallback is \
                 'null' (a constant value belongs in the sidecar, gated by review)"
            )),
        },
        "round" => match text.to_ascii_lowercase().as_str() {
            // One mode. Rounding is a value change, and the declaration is
            // what authorises it; a second mode would be a second thing to
            // get wrong about money.
            "half_away" => Ok(ColOpt::RoundHalfAway),
            other => Err(format!(
                "round = {other:?} is not supported; the only declarable rounding is 'half_away' \
                 (half away from zero). Without it, a value with more fractional digits than \
                 the scale is refused."
            )),
        },
        // A declared reading: the century of a two-digit year, or the unit of
        // a count. Each is a fact about the world no value in a file states,
        // so the planner never tries it undeclared — and, declared, the
        // reviewed `.tdy.sql` is what authorises it.
        // A plain decimal integer: ' 30', '+30' and '030' are refused rather
        // than read, since a declaration is spelled the one way it means.
        "year_pivot" => match text.parse::<u8>() {
            Ok(p) if p <= 100 && p.to_string() == text => Ok(ColOpt::YearPivot(p)),
            _ => Err(format!(
                "year_pivot = {text:?} is out of range; it is the two-digit year (0..=100) \
                 from which 19xx begins — '30' reads 29 as 2029 and 30 as 1930"
            )),
        },
        // A declared reading of a *shape*: in a member that has neither this
        // column nor its partner, the header cells are this column's values
        // ('header') or the cells beneath them are ('cells'). No value in a
        // wide file states either, so the planner never unpivots undeclared.
        // The header cells that are the key column's values, when the type
        // alone cannot say (every header cell reads as text).
        "keys" => Ok(ColOpt::Keys(split_list(&text)?)),
        // Which row of a header declared in several rows (`header_rows`)
        // holds this from = 'header' column's values, counted from the top.
        "row" => match text.parse::<u32>() {
            Ok(r) if r >= 1 && r.to_string() == text => Ok(ColOpt::Row(r)),
            _ => Err(format!(
                "row = {text:?} is not a header row; it is the row of the header, counted \
                 from 1 at its top, that holds this column's values (row = '1')"
            )),
        },
        // What this source writes for "no value", beyond the vocabulary every
        // typed column already reads as NULL. `.....` and `x` are a statistics
        // office's conventions, not facts a value states, so the planner never
        // guesses one: undeclared, such a cell is a value that does not type.
        "na_values" => match split_list(&text)? {
            list if list.is_empty() => Err(format!(
                "na_values = {text:?} lists nothing; it is a comma-separated list of the                  cells that mean \"no value\" in this column, e.g. '....., x'"
            )),
            list => Ok(ColOpt::NaValues(list)),
        },
        // Whitespace is trimmed from every cell, and a cell that is then empty
        // is NULL. That is a choice about what the file means, and for a
        // column whose line breaks or padding are content it is the wrong
        // one; the declaration says so.
        "whitespace" => match text.to_ascii_lowercase().as_str() {
            "keep" => Ok(ColOpt::KeepWhitespace),
            other => Err(format!(
                "whitespace = {other:?} is not a setting. The only one is 'keep': the column's \
                 cells are read exactly as written — nothing trimmed, and a cell of only \
                 whitespace a value, not NULL"
            )),
        },
        "from" => match text.to_ascii_lowercase().as_str() {
            "header" => Ok(ColOpt::From(Wide::Header)),
            "cells" => Ok(ColOpt::From(Wide::Cells)),
            // Where the member is, not what it holds: the same value in
            // every row of one member.
            "file_name" => Ok(ColOpt::Source(crate::spec::SourcePart::FileName)),
            "file_stem" => Ok(ColOpt::Source(crate::spec::SourcePart::FileStem)),
            "sheet" => Ok(ColOpt::Source(crate::spec::SourcePart::Sheet)),
            // Rows that hold a label and nothing else, heading the rows
            // under them: the label is this column's value in those rows.
            "section_labels" => Ok(ColOpt::Sections),
            other => Err(format!(
                "from = {other:?} is not supported; a column of a wide member is read from \
                 the 'header' (the key: one value per unpivoted column) or from the 'cells' \
                 under it (the value), a column the file does not hold from the member's \
                 'file_name', its 'file_stem' (the name without its extension) or its 'sheet', \
                 and a column written as rows that head sections from the 'section_labels'"
            )),
        },
        // What of the file name (or sheet name) is the value: the first
        // capture group, or the whole match when the pattern has none. For
        // section labels, also which one-cell rows are labels.
        "pattern" => match regex::Regex::new(&text) {
            Err(e) => Err(format!("pattern = {text:?} is not a regular expression: {e}")),
            Ok(re) if re.captures_len() > 2 => Err(format!(
                "pattern = {text:?} has {} capture groups, but one column takes one value; \
                 use a single group",
                re.captures_len() - 1
            )),
            Ok(_) => Ok(ColOpt::Pattern(text)),
        },
        // How the column's dates are written, when it is none of the layouts
        // tdy tries by itself. Declared, the listed formats are the only
        // readings tried, and what a member's column may be read with.
        "format" => Ok(ColOpt::Format(text)),
        "epoch" => serde_json::from_value::<crate::spec::EpochUnit>(serde_json::Value::String(
            text.to_ascii_lowercase(),
        ))
        .map(ColOpt::Epoch)
        .map_err(|_| {
            format!(
                "epoch = {text:?} is not a unit tdy reads; the units are 'seconds', \
                 'milliseconds', 'microseconds' (since 1970) and 'excel_days' (a \
                 spreadsheet serial, days since 1899-12-30)"
            )
        }),
        other => Err(format!(
            "unknown column option `{other}`. Known: matches (header cells this column \
             may be read from), if_missing ('null' to fill the column with nulls in a \
             file that lacks it), round ('half_away' to round a value with more fractional \
             digits than the scale instead of refusing it), year_pivot ('N', the century \
             window of a two-digit year), epoch ('seconds', 'milliseconds', 'microseconds' \
             or 'excel_days', a count read as a date), pointer ('/a/b', where inside a JSON \
             value the column's value lives), na_values ('....., x', cells of this column \
             that mean \"no value\" and are read as NULL), whitespace ('keep', a TEXT column's cells \
             read untrimmed), from ('header' or 'cells', the two columns \
             of a declared wide reading; 'file_name', 'file_stem' or 'sheet', a column read \
             from the member's name; 'section_labels', a column read from the rows that head \
             sections), pattern ('(\\d{{4}})', the part of that name or label that is the \
             value), keys ('a, b', the header cells a from = 'header' \
             column takes), row ('1', the row of a header in several rows that a \
             from = 'header' column takes), format ('%b %d, %Y', a strftime layout a DATE or TIMESTAMP column \
             is written in; repeat the option for several)."
        )),
    }
}

/// An identifier's name, folded the way SQL folds it.
///
/// Unquoted identifiers are case-insensitive in SQL and DataFusion lowercases
/// them when planning, and tdy's own output columns are lowercased by
/// `sniff::sanitize`. So a target written the natural way —
/// `CREATE TABLE sales (Betrag DECIMAL(14,2))`, copying the spelling off the
/// spreadsheet — has to fold too, or it could never match a column tdy
/// produces. A quoted `"Betrag"` keeps its case, which is exactly what quoting
/// means everywhere else in SQL.
fn ident_name(i: &Ident) -> String {
    match i.quote_style {
        Some(_) => i.value.clone(),
        None => i.value.to_lowercase(),
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(80).collect()
}

/// Where a column comes from in a member laid out wide (`from = '…'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wide {
    /// The key: the header cells of the unpivoted columns are its values.
    Header,
    /// The value: the cells under those headers.
    Cells,
}

/// A column whose value is where the member is (`from = 'file_name'`,
/// `'file_stem'` or `'sheet'`), not something the member holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromFile {
    pub part: crate::spec::SourcePart,
    /// What of that name is the value: the first capture group, or the whole
    /// match. Absent, the whole name.
    pub pattern: Option<String>,
}

impl FromFile {
    /// The part as a person calls it.
    pub fn what(&self) -> &'static str {
        match self.part {
            crate::spec::SourcePart::Sheet => "sheet name",
            _ => "file name",
        }
    }

    /// The declaration, as it is written in a target.
    pub fn declared(&self) -> String {
        let part = match self.part {
            crate::spec::SourcePart::FileName => "file_name",
            crate::spec::SourcePart::FileStem => "file_stem",
            crate::spec::SourcePart::Sheet => "sheet",
            crate::spec::SourcePart::Path => "path",
            crate::spec::SourcePart::Region => "region",
        };
        match &self.pattern {
            Some(p) => format!("from = '{part}', pattern = '{p}'"),
            None => format!("from = '{part}'"),
        }
    }
}

/// A column whose values are the file's section labels
/// (`from = 'section_labels'`): rows that hold one cell and head the rows
/// under them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromLabels {
    /// Which one-cell rows are labels, and what of each is the value: the
    /// first capture group, or the whole match. Absent, every row holding
    /// only its first cell is a label, whole.
    pub pattern: Option<String>,
}

impl FromLabels {
    /// The declaration, as it is written in a target.
    pub fn declared(&self) -> String {
        match &self.pattern {
            Some(p) => format!("from = 'section_labels', pattern = '{p}'"),
            None => "from = 'section_labels'".to_string(),
        }
    }
}

/// One declared output column.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetColumn {
    pub name: String,
    /// Header cells this column may be read from, beyond its own name.
    ///
    /// Needed because a target names what you *want* — `amount` — while
    /// the files are somebody else's exports and say `Betrag`, `Betrag CHF`,
    /// `Amount`. No amount of normalising bridges that; only a human saying
    /// so does. They are declared, versioned and reviewable, which is the
    /// point: the alternative is a planner guessing at synonyms.
    pub matches: Vec<String>,
    /// The Arrow type this column must have. Held as Arrow rather than as
    /// [`crate::spec::DType`] on purpose: `DType::Date` carries a per-file
    /// strftime format that a target must not pin, so comparing `DType`s would
    /// force the target to invent one. The Arrow type is exactly the part that
    /// is common to every file, which is exactly what a contract should hold.
    pub dtype: ArrowType,
    pub nullable: bool,
    /// `if_missing = 'null'`: a member that has no source for this column
    /// still fits, with the column null in every row.
    ///
    /// This is the *declared-absent* case — one export predates the column —
    /// and the declaration is what authorises it: the fill is written here,
    /// versioned and reviewed, so the planner is executing a decision rather
    /// than making one. Only valid on a nullable column, refused otherwise at
    /// parse, because a NOT NULL column of nulls could never conform anyway
    /// and the contradiction should be caught in the file that states it.
    pub if_missing_null: bool,
    /// `round = 'half_away'`: a value with more fractional digits than the
    /// scale is rounded half away from zero rather than refused. Rounding is
    /// a value change, so it is declared here — in the reviewed
    /// declaration, which is what authorises it — and it is part of
    /// `target_hash` for the same reason `if_missing_null` is.
    pub round: bool,
    /// `year_pivot = 'N'`: two-digit years are read, with this window. Only on
    /// a DATE or TIMESTAMP column. Undeclared, the planner never tries a `%y`
    /// format — the century is a fact no value states — and declared, the
    /// reading needs no review: the declaration is the authorisation, as for
    /// `round`. Part of `target_hash`.
    pub year_pivot: Option<u8>,
    /// `epoch = '<unit>'`: the column is a count in this unit (a spreadsheet
    /// serial for `excel_days`), and that is the only reading tried for it.
    /// Only on a DATE or TIMESTAMP column. Part of `target_hash`.
    pub epoch: Option<crate::spec::EpochUnit>,
    /// `pointer = '/a/b'`: an RFC 6901 pointer **into** the value of the
    /// top-level key this column binds (by `matches` or its own name). The
    /// planner writes it as the member's `ColumnSpec.pointer`, so the
    /// executor's existing semantics apply: resolving to nothing is a null,
    /// landing on an object or an array is an error. Only meaningful for a
    /// JSON member, and refused at fit time on anything else. Part of
    /// `target_hash`.
    pub pointer: Option<String>,
    /// `from = 'header' | 'cells'`: how this column is read from a member
    /// laid out **wide** — one column per key (`2021 | 2022 | 2023`) where
    /// the target wants one row per key. Declared on exactly two columns
    /// together: the key, whose values are those header cells, and the
    /// value, whose values are the cells under them. A fallback, not a
    /// requirement: a member that has both columns by name binds by name.
    /// Undeclared, the planner never unpivots — in a wide file the value
    /// column's name appears nowhere, so only the declaration says what the
    /// cells are. Part of `target_hash`.
    pub from: Option<Wide>,
    /// `row = 'k'`, on a `from = 'header'` column under a header declared in
    /// several rows (`header_rows = 'N'`): the column's values are the cells
    /// of header row `k`, counted from 1 at the top. With it, several
    /// columns may be `from = 'header'`, one per row: `2020` over `Q1` is a
    /// year and a quarter. Part of `target_hash` when set.
    pub header_row: Option<u32>,
    /// `na_values = '....., x'`: cells of this column that mean "no value"
    /// and are read as NULL, beyond the vocabulary every typed column already
    /// carries (and the only ones a TEXT column reads so). Matched after
    /// trimming and without regard to case, as the executor matches a
    /// sidecar's `na_values`. Never inferred — which token a source uses for
    /// a missing value is a convention no cell states — and enforced: a
    /// member's column must read every listed token as NULL. Nullable columns
    /// only. Part of `target_hash`.
    pub na_values: Vec<String>,
    /// `whitespace = 'keep'`: the column's cells are read exactly as the
    /// file writes them — nothing is trimmed, and a cell of only whitespace
    /// is a value, not NULL. TEXT columns only. Never inferred, enforced in
    /// both directions (a member's column keeps whitespace exactly when the
    /// target says so), and part of `target_hash` when set.
    pub keep_whitespace: bool,
    /// `keys = 'Q1, Q2, Q3, Q4'`, on the `from = 'header'` column only: the
    /// header cells that are its values. Listed, exactly those columns are
    /// unpivoted; unlisted, every header cell no declared column claims that
    /// reads as the column's type is. Required on a TEXT key, where every
    /// header cell reads. Compared as `matches` compares names. Part of
    /// `target_hash`.
    pub keys: Vec<String>,
    /// `format = '%a %b %d %H:%M:%S %z %Y'`, DATE and TIMESTAMP only, and
    /// repeatable: the strftime layouts the column is written in. Declared,
    /// they replace the layouts `fit` tries by itself — nothing else is
    /// read — and `conform` holds a member's column to one of them. Part of
    /// `target_hash` when set.
    pub formats: Vec<String>,
    /// `from = 'file_name' | 'file_stem' | 'sheet'`, with an optional
    /// `pattern`: the column is not in the member at all — its value is the
    /// member's name, or the part of it the pattern takes, the same in every
    /// row. Never bound to a column of the file and never inferred; the plan
    /// is a `source_name` transform, which `conform` holds a member to. A
    /// name the pattern does not match, or takes nothing from, refuses the
    /// member. Part of `target_hash`.
    pub source: Option<FromFile>,
    /// `from = 'section_labels'`, with an optional `pattern`: in a member
    /// that does not hold this column, its values are the rows that hold only
    /// their first cell — each heads the rows under it, down to the next. A
    /// fallback, as the wide reading is: a member that has the column binds
    /// it by name. The plan is a `section_labels` transform, which `conform`
    /// holds a member to. Never inferred: nothing in a file marks such a row
    /// as a label rather than a record whose values are missing. At most one
    /// column of a target. Part of `target_hash`.
    pub sections: Option<FromLabels>,
}


/// What a target says its text members are: `format = 'json'` or
/// `'delimited'`, in place of the guess from a file's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFormat {
    Delimited,
    Json,
}

impl FileFormat {
    pub fn label(self) -> &'static str {
        match self {
            FileFormat::Delimited => "delimited",
            FileFormat::Json => "json",
        }
    }
}

/// Is `format` a layout the executor reads back for a column of `dtype`?
/// Checked by writing one instant with it and reading that with the
/// executor's own function, so a declaration accepted here cannot fail for
/// its shape at the first value.
fn check_strftime(format: &str, dtype: &ArrowType, pivot: Option<u8>) -> std::result::Result<(), String> {
    use chrono::format::{Item, StrftimeItems};
    use std::fmt::Write as _;
    if format.trim().is_empty() {
        return Err("format = '' is no layout; write a strftime format such as '%d %B %Y'".to_string());
    }
    if StrftimeItems::new(format).any(|i| matches!(i, Item::Error)) {
        return Err(format!(
            "format = {format:?} is not a strftime format chrono reads; a specifier in it is unknown"
        ));
    }
    if format.contains("%s") {
        return Err(format!(
            "format = {format:?} reads a count of seconds since 1970, which is the `epoch` option's \
             to declare: write epoch = 'seconds'"
        ));
    }
    if format.contains("%Z") {
        return Err(format!(
            "format = {format:?}: %Z is a time zone's name (EST, CEST), which tdy does not resolve — \
             it would be skipped and the value read in the declared offset. Declare the column \
             TEXT, or use %z where the values carry a numeric offset"
        ));
    }
    let offset = format.contains("%z") || format.contains("%:z") || format.contains("%#z");
    let zoned = matches!(dtype, ArrowType::Timestamp(_, Some(_)));
    if offset && !zoned {
        return Err(format!(
            "format = {format:?} reads an offset (%z), so each value states its own instant; \
             declare the column TIMESTAMP WITH TIME ZONE and the offset to show it in, \
             WITH (timezone = '+00:00')"
        ));
    }
    if format.contains("%y") && pivot.is_none() {
        return Err(format!(
            "format = {format:?} reads a two-digit year (%y), whose century no value states; \
             declare the window too: year_pivot = '…'"
        ));
    }
    let instant = chrono::FixedOffset::east_opt(2 * 3600)
        .and_then(|o| {
            chrono::NaiveDate::from_ymd_opt(2021, 11, 23)?
                .and_hms_micro_opt(14, 35, 47, 123_456)?
                .and_local_timezone(o)
                .single()
        })
        .expect("a fixed instant");
    let mut written = String::new();
    if write!(written, "{}", instant.format(format)).is_err() {
        return Err(format!("format = {format:?} is not a strftime format chrono writes"));
    }
    let spec_type = match dtype {
        ArrowType::Date32 => crate::spec::DType::Date { format: format.to_string() },
        ArrowType::Timestamp(_, tz) => crate::spec::DType::Timestamp {
            format: format.to_string(),
            timezone: tz.as_ref().filter(|z| z.as_ref() != TZ_PLACEHOLDER).map(|z| z.to_string()),
        },
        _ => return Ok(()),
    };
    let col = crate::spec::ColumnSpec {
        name: "c".to_string(),
        source: None,
        dtype: spec_type,
        nullable: false,
        parse: crate::spec::ValueParsing { year_pivot: pivot.filter(|_| format.contains("%y")), ..Default::default() },
        pointer: None,
    };
    crate::engine::build_column_at(&col, &[written.as_str()], 0).map(|_| ()).map_err(|e| {
        format!(
            "format = {format:?} does not read {} — {written:?}, a value written with it, is refused: {}",
            if matches!(dtype, ArrowType::Date32) { "a date" } else { "a timestamp" },
            first_line(&format!("{e:#}"))
        )
    })
}

/// How a file's header cell is matched to a declared column name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchMode {
    /// Byte-for-byte.
    Exact,
    /// Case, whitespace and punctuation folded — `Betrag (CHF)` == `betrag chf`.
    #[default]
    Normalized,
}

/// Which reading of an all-numeric date is preferred when more than one parses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    Dmy,
    Mdy,
    Ymd,
}

/// How much of a member is read before its plan is accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verify {
    /// Every row. The honest default: shape is proved statically, but values
    /// are only proved by parsing them.
    #[default]
    Full,
    /// The bounded prefix `dry_run` already reads.
    Head,
}

/// Where a member's plan is kept once `tdy fit` has proved it.
///
/// A fact about storage, not about meaning: the same plan proves the same
/// thing wherever it is written down, so this is not part of
/// `lockfile::target_hash` and switching it voids no proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlanStore {
    /// One `<file>.tdy.toml` per member, beside it — what tdy always did.
    #[default]
    Sidecars,
    /// One table of distinct plans in the lock, each member naming the one
    /// it uses. A member that has a sidecar file still reads it: a
    /// `manual` sidecar is how one member gets a different plan.
    Lock,
}

/// A declared dataset: the columns, and where its members come from.
#[derive(Debug, Clone)]
pub struct Target {
    pub name: String,
    pub columns: Vec<TargetColumn>,
    /// Globs, relative to the directory holding the target file.
    pub files: Vec<String>,
    /// Globs subtracted from `files`.
    pub exclude: Vec<String>,
    pub match_mode: MatchMode,
    pub date_order: Option<DateOrder>,
    pub verify: Verify,
    /// Which character is the decimal point in these files.
    ///
    /// Not part of the Arrow type — like `date_order`, it constrains only the
    /// planner. It exists for the same reason: `1.234` is either one-point-two
    /// or one thousand two hundred and thirty-four, nothing in the column says
    /// which, and guessing is a thousandfold error nobody would notice.
    pub decimal_separator: Option<char>,
    /// The declaration as written, verbatim.
    ///
    /// Carried for the frame proposer's prompt — the human's own SQL, with
    /// its comments, is the best statement of intent a model can be shown.
    /// Never part of `target_hash`, which fingerprints meaning.
    pub sql: String,
    /// The fixed offset every `TIMESTAMP WITH TIME ZONE` column carries.
    ///
    /// The offset is part of the Arrow type, so a target has to be able to say
    /// it — otherwise a spec that declares one could never conform to anything
    /// a target is able to express. SQL has no per-column syntax for a
    /// specific offset, so it is declared once for the dataset.
    pub timezone: Option<String>,
    /// Add `_member` and `_row` to the dataset's schema.
    ///
    /// Opt-in, because a dataset's schema is what the declaration says it is
    /// and no column may appear that the declaration did not ask for. Part of
    /// `target_hash` for the same reason `if_missing_null` is: turning it on
    /// changes the shape, so it voids the proofs that were about the old one.
    ///
    /// `_member` is the member's lock-relative path, `_row` its 1-based row
    /// number **within that member**. Both are facts `dataset()` knows and
    /// nothing downstream could recover — which is why an error message could
    /// always name a row and a query never could.
    pub provenance: bool,
    /// Where a member's plan is kept: its sidecar (the default) or the lock.
    /// Not part of `target_hash` — see [`PlanStore`].
    pub plans: PlanStore,
    /// `sheet = 'NAME'`: in a workbook, the table is on the sheet of exactly
    /// this name, and that is the only sheet read. It settles what no
    /// elimination can: several sheets that each produce the declared table
    /// (one per measure, say) and only one is this dataset. A workbook
    /// without such a sheet is refused naming the sheets it has; a member
    /// that is not a workbook is unaffected. Enforced by `conform`, and part
    /// of `target_hash` when set.
    pub sheet: Option<String>,
    /// `ranges = 'C46:R61, C80:R95'`: in a workbook, the cells that hold the
    /// table — several tables on one sheet, each its own range and its own
    /// member, in the order listed. Stored in one spelling (`C46:R61`). It
    /// takes the place of the split at blank rows: nothing is searched for,
    /// and nothing outside the ranges is read. A member that is not a
    /// workbook is unaffected, as for `sheet`. Enforced by `conform`, and
    /// part of `target_hash` when set.
    pub ranges: Vec<String>,
    /// `encoding = 'windows-1252'`: what a text member that does not state
    /// its own encoding is read as, in place of a statistical guess. Stored
    /// as encoding_rs names it, lowercased. A member that is valid UTF-8
    /// with non-ASCII bytes, or UTF-16, states its encoding and keeps it
    /// (with a note); one that is not text in the declared encoding is
    /// refused. Says nothing about a workbook or a JSON file. Enforced by
    /// `conform`, and part of `target_hash` when set.
    pub encoding: Option<String>,
    /// `format = 'json'` or `'delimited'`: what a member that is not a
    /// workbook is read as, in place of the guess from its file name
    /// (`tweets.txt` holding one JSON record per line). Never inferred from
    /// content; enforced by `conform`; part of `target_hash` when set.
    pub format: Option<FileFormat>,
    /// `header_rows = 'N'` (2 to 8): the header of every delimited or
    /// workbook member is `N` rows, read as `promote_header` reads them —
    /// the upper rows filled rightward (a merged `2020` over four quarters),
    /// each column named by its filled cells joined with a space. Never
    /// inferred: one row of names over a row of values and two rows of
    /// header look the same. Says nothing about a JSON member. Enforced by
    /// `conform`, and part of `target_hash` when set.
    pub header_rows: Option<u32>,
}

/// A target's declared wide reading: the columns read from the header and
/// the one read from the cells under it.
#[derive(Debug, Clone)]
pub struct WideDecl<'a> {
    /// The `from = 'header'` columns: one, or one per declared header `row`,
    /// in the order the target declares them.
    pub keys: Vec<&'a TargetColumn>,
    /// The `from = 'cells'` column.
    pub value: &'a TargetColumn,
}

impl<'a> WideDecl<'a> {
    /// The first (and, without `row`, the only) key column: the one a
    /// refusal of the whole reading is reported on.
    pub fn key(&self) -> &'a TargetColumn {
        self.keys[0]
    }

    /// Is `name` one of the reading's columns, a key or the value?
    pub fn holds(&self, name: &str) -> bool {
        self.value.name == name || self.keys.iter().any(|k| k.name == name)
    }

    /// Whether the keys are rows of a header in several rows (`row = 'k'`),
    /// and not the header cell as a whole.
    pub fn by_row(&self) -> bool {
        self.keys.iter().any(|k| k.header_row.is_some())
    }
}

/// `ranges = '…'`: A1 ranges, in one spelling, none overlapping another — a
/// cell read by two members is counted twice by every total.
fn parse_ranges(text: &str) -> std::result::Result<Vec<String>, String> {
    type Rect = ((u32, u32), (u32, u32));
    let mut rects: Vec<Rect> = Vec::new();
    for item in split_list(text)? {
        let rect @ ((r0, c0), (r1, c1)) = crate::spec::parse_a1_range(&item).map_err(|e| {
            format!("ranges: {e:#}. A range is written as the spreadsheet addresses it: 'C46:R61'")
        })?;
        // Excel's own grid. Past it no cell exists, so the range is a typo.
        if r1 >= 1_048_576 || c1 >= 16_384 {
            return Err(format!("ranges: {item:?} reaches past the last cell a sheet can hold (XFD1048576)"));
        }
        if r1 == r0 {
            return Err(format!(
                "ranges: {item:?} is one row; a table is a header and at least one row under it"
            ));
        }
        if let Some(other) = rects.iter().find(|((a0, b0), (a1, b1))| r0 <= *a1 && *a0 <= r1 && c0 <= *b1 && *b0 <= c1) {
            return Err(format!(
                "ranges: {} and {} share cells; each range is a table of its own, and a cell in \
                 two of them would be counted twice",
                crate::spec::a1_text(*other),
                crate::spec::a1_text(rect)
            ));
        }
        rects.push(rect);
    }
    if rects.is_empty() {
        return Err("ranges = '' names no cells; write the range of each table ('C46:R61, \
                    C80:R95'), or remove the option"
            .to_string());
    }
    Ok(rects.into_iter().map(crate::spec::a1_text).collect())
}

impl Target {
    /// The declared wide reading — the `from = 'header'` column(s) and the
    /// `from = 'cells'` column — when the target declares one.
    pub fn wide(&self) -> Option<WideDecl<'_>> {
        let keys: Vec<&TargetColumn> =
            self.columns.iter().filter(|c| c.from == Some(Wide::Header)).collect();
        let value = self.columns.iter().find(|c| c.from == Some(Wide::Cells))?;
        (!keys.is_empty()).then_some(WideDecl { keys, value })
    }

    /// The column declared `from = 'section_labels'`, if any (at most one).
    pub fn sections(&self) -> Option<&TargetColumn> {
        self.columns.iter().find(|c| c.sections.is_some())
    }

    /// Whether this target binds any column by name: a column named other
    /// than a synthetic positional `col_N`, or one that says which header
    /// cells it reads (`matches`). A target of `col_N` alone — the draft of
    /// a headerless frame — binds by position by construction, so a headed
    /// block failing it is no evidence that reading the file another way is
    /// wrong; `report::expand_units` asks its "this file is read whole"
    /// question only of a target that does name something.
    pub fn names_a_column(&self) -> bool {
        let positional = |n: &str| {
            n.strip_prefix("col_").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        };
        self.columns.iter().any(|c| c.source.is_none() && (!c.matches.is_empty() || !positional(&c.name)))
    }

    /// Parse a target from SQL text.
    ///
    /// Accepts exactly one `CREATE TABLE` statement. Anything else is refused
    /// with a message naming what was found, because a file that silently
    /// declared only its first of two tables would be the quietest possible
    /// way to query the wrong dataset.
    pub fn parse(sql: &str) -> Result<Target> {
        let statements = Parser::parse_sql(&GenericDialect {}, sql)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("the target is not valid SQL")?;

        // Exactly one statement, and it must be the declaration. Anything else
        // — a second CREATE TABLE, an ALTER, a DROP, a stray SELECT — is
        // refused rather than skipped. A target file whose second half was
        // silently ignored is the quietest possible way to query something
        // other than what the file appears to say.
        if statements.len() != 1 {
            anyhow::bail!(
                "a target is exactly one CREATE TABLE statement, but this file has {}. \
                 tdy does not execute SQL from a target — it only reads the declaration — \
                 so anything else here would be silently ignored.",
                statements.len()
            );
        }
        let create = match statements.into_iter().next() {
            Some(Statement::CreateTable(c)) => c,
            Some(other) => anyhow::bail!(
                "a target must be a CREATE TABLE statement; this file starts with:\n  {}",
                first_line(&other.to_string())
            ),
            None => anyhow::bail!("the target file is empty"),
        };

        // A CTAS or a LIKE/CLONE has no column list of its own to check
        // against, and executing the query is not something a target does.
        if create.query.is_some() {
            anyhow::bail!(
                "a target declares columns, it does not compute them: \
                 `CREATE TABLE … AS SELECT` is not a target. Write the column list out."
            );
        }
        if create.like.is_some() || create.clone.is_some() {
            anyhow::bail!(
                "`CREATE TABLE … LIKE`/`CLONE` copies a shape tdy cannot see. \
                 Write the column list out."
            );
        }
        // Table-level constraints land here rather than on a column, and were
        // being dropped in silence while the identical column-level clause was
        // refused. Both are promises tdy will not keep, so both are refused.
        if let Some(c) = create.constraints.first() {
            anyhow::bail!(
                "unsupported table constraint `{c}`. A target declares names, types and \
                 nullability; PRIMARY KEY, UNIQUE, CHECK and FOREIGN KEY are not enforced \
                 and would be a promise tdy cannot keep."
            );
        }

        let name = create
            .name
            .0
            .last()
            .map(ident_name)
            .unwrap_or_default();

        let mut columns = Vec::with_capacity(create.columns.len());
        let mut errs: Vec<String> = Vec::new();
        for c in &create.columns {
            let cname = ident_name(&c.name);
            // SQL's default is nullable; NOT NULL and an explicit NULL both
            // say so outright.
            let mut nullable = true;
            let mut matches: Vec<String> = Vec::new();
            let mut if_missing_null = false;
            let mut round = false;
            let mut year_pivot: Option<u8> = None;
            let mut epoch: Option<crate::spec::EpochUnit> = None;
            let mut pointer: Option<String> = None;
            let mut from: Option<Wide> = None;
            let mut header_row: Option<u32> = None;
            let mut source: Option<crate::spec::SourcePart> = None;
            let mut sections = false;
            let mut pattern: Option<String> = None;
            let mut keys: Vec<String> = Vec::new();
            let mut na_values: Vec<String> = Vec::new();
            let mut keep_whitespace = false;
            let mut formats: Vec<String> = Vec::new();
            let mut twice: Vec<&str> = Vec::new();
            for opt in &c.options {
                match &opt.option {
                    ColumnOption::NotNull => nullable = false,
                    ColumnOption::Null => nullable = true,
                    ColumnOption::Options(opts) => {
                        for o in opts {
                            match column_option(o) {
                                Ok(ColOpt::Matches(m)) => matches.extend(m),
                                Ok(ColOpt::IfMissingNull) => if_missing_null = true,
                                Ok(ColOpt::RoundHalfAway) => round = true,
                                Ok(ColOpt::YearPivot(p)) => {
                                    if year_pivot.replace(p).is_some() {
                                        twice.push("year_pivot");
                                    }
                                }
                                Ok(ColOpt::Epoch(u)) => {
                                    if epoch.replace(u).is_some() {
                                        twice.push("epoch");
                                    }
                                }
                                Ok(ColOpt::Pointer(p)) => {
                                    if pointer.replace(p).is_some() {
                                        twice.push("pointer");
                                    }
                                }
                                Ok(ColOpt::Keys(k)) => keys.extend(k),
                                Ok(ColOpt::Row(r)) => {
                                    if header_row.replace(r).is_some() {
                                        twice.push("row");
                                    }
                                }
                                Ok(ColOpt::NaValues(n)) => na_values.extend(n),
                                Ok(ColOpt::KeepWhitespace) => {
                                    if std::mem::replace(&mut keep_whitespace, true) {
                                        twice.push("whitespace");
                                    }
                                }
                                Ok(ColOpt::Format(f)) => {
                                    if formats.contains(&f) {
                                        twice.push("the same format");
                                    } else {
                                        formats.push(f);
                                    }
                                }
                                Ok(ColOpt::From(w)) => {
                                    if from.replace(w).is_some() || source.is_some() || sections {
                                        twice.push("from");
                                    }
                                }
                                Ok(ColOpt::Source(part)) => {
                                    if source.replace(part).is_some() || from.is_some() || sections {
                                        twice.push("from");
                                    }
                                }
                                Ok(ColOpt::Sections) => {
                                    if std::mem::replace(&mut sections, true)
                                        || from.is_some()
                                        || source.is_some()
                                    {
                                        twice.push("from");
                                    }
                                }
                                Ok(ColOpt::Pattern(p)) => {
                                    if pattern.replace(p).is_some() {
                                        twice.push("pattern");
                                    }
                                }
                                Err(e) => errs.push(format!("column `{cname}`: {e}")),
                            }
                        }
                    }
                    _ => errs.push(format!(
                        "column `{cname}`: unsupported column option {}. A target declares a \
                         name, a type and a nullability; constraints are not enforced and \
                         would be a promise tdy cannot keep.",
                        opt.option
                    )),
                }
            }
            if if_missing_null && !nullable {
                errs.push(format!(
                    "column `{cname}`: if_missing = 'null' on a NOT NULL column is a \
                     contradiction — a file without the column would produce nulls the \
                     column forbids"
                ));
            }
            if !na_values.is_empty() && !nullable {
                errs.push(format!(
                    "column `{cname}`: na_values on a NOT NULL column is a contradiction — \
                     each listed cell would be a NULL the column forbids"
                ));
            }
            if !na_values.is_empty() && from == Some(Wide::Header) {
                errs.push(format!(
                    "column `{cname}`: na_values cannot be declared on the from = 'header' \
                     column — a header cell is a key, and a key that means \"no value\" \
                     is a column to leave out of keys"
                ));
            }
            for o in twice {
                // A list may repeat; a reading may not — the second would
                // silently overrule the first.
                errs.push(format!("column `{cname}`: {o} is set more than once"));
            }
            if year_pivot.is_some() && epoch.is_some() {
                errs.push(format!(
                    "column `{cname}`: year_pivot and epoch are two different readings of one \
                     value — a two-digit year is written, a count is not; declare one"
                ));
            }
            if !keys.is_empty() && from != Some(Wide::Header) {
                errs.push(format!(
                    "column `{cname}`: keys lists the header cells a from = 'header' column \
                     reads, and this column is not one"
                ));
            }
            if header_row.is_some() && from != Some(Wide::Header) {
                errs.push(format!(
                    "column `{cname}`: row says which row of the header a from = 'header' \
                     column reads, and this column is not one"
                ));
            }
            if pattern.is_some() && source.is_none() && !sections {
                errs.push(format!(
                    "column `{cname}`: pattern says what part of a file name, sheet name or \
                     section label is the column's value, and this column is not read from \
                     one — add from = 'file_name', 'file_stem', 'sheet' or 'section_labels'"
                ));
            }
            if sections && pointer.is_some() {
                errs.push(format!(
                    "column `{cname}`: from = 'section_labels' and pointer cannot be declared \
                     together — a pointer reads inside a JSON value, and a JSON member has \
                     no rows that head sections"
                ));
            }
            if source.is_some() {
                // The value is the member's name: there is no column of the
                // file to match, no cell to read differently or to be missing.
                for (set, name) in [
                    (!matches.is_empty(), "matches"),
                    (pointer.is_some(), "pointer"),
                    (if_missing_null, "if_missing"),
                    (epoch.is_some(), "epoch"),
                    (!na_values.is_empty(), "na_values"),
                    (keep_whitespace, "whitespace"),
                ] {
                    if set {
                        errs.push(format!(
                            "column `{cname}`: {name} says how a column of the file is read, \
                             and this column is read from the member's name (from); declare one"
                        ));
                    }
                }
            }
            if from.is_some() {
                // Each of these is another answer to "where does this
                // column's value come from", and two answers is one too many.
                for (set, name) in [
                    (pointer.is_some(), "pointer"),
                    (if_missing_null, "if_missing"),
                    (epoch.is_some(), "epoch"),
                ] {
                    if set {
                        errs.push(format!(
                            "column `{cname}`: from and {name} cannot be declared together"
                        ));
                    }
                }
            }
            match arrow_type_of(&c.data_type) {
                Ok(dtype) => {
                    if round && !matches!(dtype, ArrowType::Decimal128(..)) {
                        errs.push(format!(
                            "column `{cname}`: round = 'half_away' only applies to a DECIMAL column"
                        ));
                    }
                    if keep_whitespace && !matches!(dtype, ArrowType::Utf8) {
                        errs.push(format!(
                            "column `{cname}`: whitespace = 'keep' only applies to a TEXT column — \
                             a number or a date has no whitespace to keep"
                        ));
                    }
                    if keep_whitespace && from == Some(Wide::Header) {
                        errs.push(format!(
                            "column `{cname}`: whitespace = 'keep' cannot be declared on the \
                             from = 'header' column — its values are header cells, matched as listed"
                        ));
                    }
                    let temporal = matches!(dtype, ArrowType::Date32 | ArrowType::Timestamp(..));
                    for (set, name) in [
                        (year_pivot.is_some(), "year_pivot"),
                        (epoch.is_some(), "epoch"),
                        (!formats.is_empty(), "format"),
                    ] {
                        if set && !temporal {
                            errs.push(format!(
                                "column `{cname}`: {name} only applies to a DATE or TIMESTAMP column"
                            ));
                        }
                    }
                    if temporal && !formats.is_empty() {
                        if epoch.is_some() {
                            errs.push(format!(
                                "column `{cname}`: format and epoch are two different readings of \
                                 one value — a written date and a count; declare one"
                            ));
                        }
                        for f in &formats {
                            if let Err(e) = check_strftime(f, &dtype, year_pivot) {
                                errs.push(format!("column `{cname}`: {e}"));
                            }
                        }
                        if year_pivot.is_some() && !formats.iter().any(|f| f.contains("%y")) {
                            errs.push(format!(
                                "column `{cname}`: year_pivot is the century of a two-digit year, \
                                 and no declared format reads one (%y); remove it, or declare the \
                                 format that does"
                            ));
                        }
                    }
                    // Every header cell reads as text, so a text key with no
                    // list would take every column no other declared column
                    // claims — a `Total` beside the quarters included — and
                    // nothing would have checked which are keys.
                    // (Under `row`, another row of the header may say which
                    // columns are keys; that is checked once every column is read.)
                    if from == Some(Wide::Header)
                        && header_row.is_none()
                        && matches!(dtype, ArrowType::Utf8)
                        && keys.is_empty()
                    {
                        errs.push(format!(
                            "column `{cname}`: from = 'header' on a TEXT column needs \
                             keys = '…' listing the header cells that are its values \
                             (e.g. 'Q1, Q2, Q3, Q4'); any header cell reads as text, so \
                             without the list nothing says which columns are keys"
                        ));
                    }
                    columns.push(TargetColumn {
                        name: cname,
                        matches,
                        dtype,
                        nullable,
                        if_missing_null,
                        round,
                        year_pivot,
                        epoch,
                        pointer,
                        from,
                        header_row,
                        keys,
                        na_values,
                        keep_whitespace,
                        formats,
                        source: source.map(|part| FromFile { part, pattern: pattern.clone() }),
                        sections: sections.then_some(FromLabels { pattern }),
                    })
                }
                Err(e) => errs.push(format!("column `{cname}`: {e}")),
            }
        }

        // A wide reading is one key and one value: the header cells are one
        // column's values and the cells under them another's. Under a header
        // in several rows, each row may be a key of its own (`row = 'k'`).
        let wide = |w: Wide| columns.iter().filter(|c| c.from == Some(w)).count();
        // (A `row` on a column that is not `from = 'header'` is refused above
        // and says nothing here: counted, it ran the checks below over no
        // column at all, and they reported an empty list.)
        let by_row =
            columns.iter().any(|c| c.from == Some(Wide::Header) && c.header_row.is_some());
        match (wide(Wide::Header), wide(Wide::Cells)) {
            (0, 0) | (1, 1) => {}
            (h, 1) if h > 1 && by_row => {}
            (h, c) => errs.push(format!(
                "from = 'header' is declared on {h} column(s) and from = 'cells' on {c}: a wide \
                 member is read through exactly one of each — the key its header cells hold, \
                 and the value in the cells under them. (Under header_rows = 'N', several \
                 columns may be from = 'header', each with the row = 'k' it reads.)"
            )),
        }
        if by_row {
            let keys: Vec<&TargetColumn> =
                columns.iter().filter(|c| c.from == Some(Wide::Header)).collect();
            for k in keys.iter().filter(|k| k.header_row.is_none()) {
                errs.push(format!(
                    "column `{}`: another from = 'header' column declares its row, so this \
                     one must too — add row = 'k', the header row that holds its values",
                    k.name
                ));
            }
            for (i, k) in keys.iter().enumerate() {
                if let Some(first) = keys[..i].iter().find(|o| o.header_row.is_some() && o.header_row == k.header_row) {
                    errs.push(format!(
                        "columns `{}` and `{}` both read header row {}; one row of the header \
                         is one column",
                        first.name,
                        k.name,
                        k.header_row.unwrap_or(0)
                    ));
                }
            }
            // Every header cell reads as text. Some row has to say which
            // columns are keys: a typed one (a year), or one that lists them.
            if !keys.iter().any(|k| !matches!(k.dtype, ArrowType::Utf8) || !k.keys.is_empty()) {
                errs.push(format!(
                    "every from = 'header' column ({}) is TEXT with no keys = '…': any header \
                     cell reads as text, so nothing says which columns are keys. List the \
                     header cells of one of them, or declare a row that is typed (a year, a date)",
                    keys.iter().map(|k| format!("`{}`", k.name)).collect::<Vec<_>>().join(", ")
                ));
            }
        }

        // One column takes the labels: two would be sections inside
        // sections, which the reading does not tell apart.
        if columns.iter().filter(|c| c.sections.is_some()).count() > 1 {
            errs.push(
                "from = 'section_labels' is declared on more than one column; the rows that \
                 head sections are read into one column, and sections inside sections are \
                 not told apart"
                    .to_string(),
            );
        }

        // A member has to hold something: with every column read from its
        // name, any file at all would fit, as one value per row of whatever.
        if !columns.is_empty() && columns.iter().all(|c| c.source.is_some()) {
            errs.push(
                "every column is read from the member's name (from = 'file_name', 'file_stem' \
                 or 'sheet'); a target needs at least one column the files hold"
                    .to_string(),
            );
        }

        let mut t = Target {
            name,
            columns,
            sql: sql.to_string(),
            files: Vec::new(),
            exclude: Vec::new(),
            match_mode: MatchMode::default(),
            date_order: None,
            verify: Verify::default(),
            timezone: None,
            decimal_separator: None,
            provenance: false,
            plans: PlanStore::default(),
            sheet: None,
            ranges: Vec::new(),
            encoding: None,
            format: None,
            header_rows: None,
        };
        // A target is hand-written and merge-conflict-prone. Two settings of
        // one option is a contradiction, and last-one-wins would resolve it
        // silently — the same reason `spec::validate` refuses duplicate column
        // names. `files` and `exclude` are lists and accumulate by design.
        let mut seen_opts: Vec<String> = Vec::new();
        for opt in &create.with_options {
            if let SqlOption::KeyValue { key, .. } = opt {
                let k = key.value.to_ascii_lowercase();
                if !matches!(k.as_str(), "files" | "exclude") {
                    if seen_opts.contains(&k) {
                        errs.push(format!(
                            "WITH option `{k}` is set more than once; remove one. \
                             (`files` and `exclude` may repeat — they are lists.)"
                        ));
                        continue;
                    }
                    seen_opts.push(k);
                }
            }
            if let Err(e) = t.apply_option(opt) {
                errs.push(e);
            }
        }

        // Resolve the placeholder left by `TIMESTAMP WITH TIME ZONE`, now that
        // the whole option list has been read.
        let zoned = t
            .columns
            .iter()
            .any(|c| matches!(&c.dtype, ArrowType::Timestamp(_, Some(z)) if z.as_ref() == TZ_PLACEHOLDER));
        match (&t.timezone, zoned) {
            (Some(tz), _) => {
                let tz = tz.clone();
                for c in &mut t.columns {
                    if let ArrowType::Timestamp(u, Some(z)) = &c.dtype {
                        if z.as_ref() == TZ_PLACEHOLDER {
                            c.dtype = ArrowType::Timestamp(*u, Some(tz.clone().into()));
                        }
                    }
                }
            }
            (None, true) => errs.push(
                "a TIMESTAMP WITH TIME ZONE column needs the offset it is in: add \
                 `WITH (timezone = '+02:00')`. The offset is part of the type, so a target \
                 that leaves it out is not saying which instant a value means."
                    .to_string(),
            ),
            (None, false) => {}
        }

        // A row of the header is declared against the header's height.
        for c in t.columns.iter().filter(|c| c.header_row.is_some()) {
            let row = c.header_row.unwrap_or(0);
            match t.header_rows {
                None => errs.push(format!(
                    "column `{}`: row = '{row}' names a row of a header in several rows, and \
                     the target declares none — add WITH (header_rows = 'N')",
                    c.name
                )),
                Some(n) if row > n => errs.push(format!(
                    "column `{}`: row = '{row}' is past the declared header (header_rows = '{n}')",
                    c.name
                )),
                Some(_) => {}
            }
        }

        if !errs.is_empty() {
            anyhow::bail!("{}", errs.join("\n"));
        }
        t.validate().map_err(|e| anyhow::anyhow!("{}", e.join("\n")))?;
        Ok(t)
    }

    /// Read and parse a target file.
    pub fn load(path: &Path) -> Result<Target> {
        let sql = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read target {}", path.display()))?;
        Target::parse(&sql).with_context(|| format!("in {}", path.display()))
    }

    fn apply_option(&mut self, opt: &SqlOption) -> std::result::Result<(), String> {
        let (key, value) = match opt {
            SqlOption::KeyValue { key, value } => (key.value.to_ascii_lowercase(), value),
            other => {
                return Err(format!(
                    "unsupported WITH option {other}; write `key = 'value'`"
                ))
            }
        };
        let text = literal_string(value).ok_or_else(|| {
            format!("WITH option `{key}` must be a quoted string, e.g. {key} = 'value'")
        })?;
        match key.as_str() {
            // A comma-separated list, because SQL has no array literal every
            // dialect agrees on. Repeating the option also works.
            "files" => self.files.extend(split_list(&text)?),
            "exclude" => self.exclude.extend(split_list(&text)?),
            "match" => {
                self.match_mode = match text.to_ascii_lowercase().as_str() {
                    "exact" => MatchMode::Exact,
                    "normalized" | "normalised" => MatchMode::Normalized,
                    other => return Err(format!("unknown match mode {other:?}; use 'exact' or 'normalized'")),
                }
            }
            "date_order" => {
                self.date_order = Some(match text.to_ascii_lowercase().as_str() {
                    "dmy" => DateOrder::Dmy,
                    "mdy" => DateOrder::Mdy,
                    "ymd" => DateOrder::Ymd,
                    other => return Err(format!("unknown date_order {other:?}; use 'dmy', 'mdy' or 'ymd'")),
                })
            }
            "decimal_separator" => {
                let mut cs = text.chars();
                match (cs.next(), cs.next()) {
                    (Some(c @ ('.' | ',')), None) => self.decimal_separator = Some(c),
                    _ => {
                        return Err(format!(
                            "decimal_separator must be '.' or ',', not {text:?}"
                        ))
                    }
                }
            }
            "timezone" => {
                // Stored as the executor spells it: the offset is part of
                // the Arrow type, which is compared as written, and a target
                // saying 'UTC' could otherwise conform to nothing — every
                // spec produces "+00:00".
                let Some(offset) = parse_fixed_offset(&text) else {
                    return Err(format!(
                        "timezone {text:?} is not a fixed offset. Use \"UTC\", \"+02:00\" or \
                         \"-0500\"; named zones are not resolved because daylight saving \
                         cannot be guessed from the value alone."
                    ));
                };
                self.timezone = Some(crate::engine::canonical_offset(offset));
            }
            "provenance" => {
                self.provenance = match text.to_ascii_lowercase().as_str() {
                    "true" | "yes" | "on" => true,
                    "false" | "no" | "off" => false,
                    other => {
                        return Err(format!(
                            "provenance = {other:?} is not a yes or a no; write \
                             `provenance = 'true'`"
                        ))
                    }
                }
            }
            "plans" => {
                self.plans = match text.as_str() {
                    "sidecars" => PlanStore::Sidecars,
                    "lock" => PlanStore::Lock,
                    other => {
                        return Err(format!(
                            "plans = {other:?} is not a place a plan can be kept; write \
                             plans = 'sidecars' (a sidecar per member, the default) or \
                             plans = 'lock' (one table of plans in the lock)"
                        ))
                    }
                }
            }
            "sheet" => {
                // As written: a sheet name is a name, and ` Q1` is another
                // sheet than `Q1` to the workbook that holds both.
                if text.is_empty() {
                    return Err("sheet = '' names no sheet; write the sheet's name as the \
                                workbook spells it, or remove the option"
                        .to_string());
                }
                self.sheet = Some(text);
            }
            "ranges" => self.ranges = parse_ranges(&text)?,
            "header_rows" => {
                // One row is what every member is read with; more than a
                // handful is a block of titles, not a header.
                match text.parse::<u32>() {
                    Ok(n) if (2..=8).contains(&n) && n.to_string() == text => {
                        self.header_rows = Some(n)
                    }
                    _ => {
                        return Err(format!(
                            "header_rows = {text:?} is not a header height tdy reads; it is \
                             the number of rows the header of every member spans, '2' to '8' \
                             (a header in one row needs no declaration)"
                        ))
                    }
                }
            }
            "encoding" => {
                use encoding_rs::{Encoding, REPLACEMENT, UTF_16BE, UTF_16LE, X_USER_DEFINED};
                let Some(enc) = Encoding::for_label(text.as_bytes()) else {
                    return Err(format!(
                        "encoding = {text:?} is not an encoding tdy knows; write a label such \
                         as 'windows-1252', 'iso-8859-2', 'shift_jis' or 'utf-8'"
                    ));
                };
                if enc == UTF_16LE || enc == UTF_16BE {
                    return Err(format!(
                        "encoding = {text:?}: a UTF-16 file is recognised by its byte order \
                         mark and needs no declaration; the option names what a file that \
                         does not state its encoding is read as"
                    ));
                }
                if enc == REPLACEMENT || enc == X_USER_DEFINED {
                    return Err(format!("encoding = {text:?} is not an encoding tdy reads text in"));
                }
                self.encoding = Some(enc.name().to_ascii_lowercase());
            }
            "format" => {
                self.format = Some(match text.as_str() {
                    "delimited" => FileFormat::Delimited,
                    "json" => FileFormat::Json,
                    "ndjson" | "jsonl" => {
                        return Err(format!(
                            "format = {text:?}: write format = 'json'. Whether a file is one \
                             document or one record per line is read from the file"
                        ))
                    }
                    other => {
                        return Err(format!(
                            "format = {other:?} is not a format a target can declare; write \
                             'delimited' (rows of separated fields: csv, tsv) or 'json' (a \
                             document, or one record per line). It says what a member that is \
                             not a workbook is read as, whatever its file name ends in"
                        ))
                    }
                })
            }
            "verify" => {
                self.verify = match text.to_ascii_lowercase().as_str() {
                    "full" => Verify::Full,
                    "head" => Verify::Head,
                    other => return Err(format!("unknown verify mode {other:?}; use 'full' or 'head'")),
                }
            }
            other => {
                return Err(format!(
                    "unknown WITH option `{other}`. Known options: files, exclude, match, \
                     date_order, verify, timezone, decimal_separator, provenance, plans, sheet, \
                     ranges, encoding, format, header_rows."
                ))
            }
        }
        Ok(())
    }

    /// Everything the executor would otherwise discover by failing.
    ///
    /// A target is hand-written, so it is untrusted input in exactly the way a
    /// sidecar is, and the same rule applies: anything that would surface later
    /// as a confusing failure belongs here as a sentence.
    pub fn validate(&self) -> std::result::Result<(), Vec<String>> {
        let mut errs = Vec::new();

        if self.name.trim().is_empty() {
            errs.push("the dataset has no name".to_string());
        }
        if self.columns.is_empty() {
            errs.push("a target must declare at least one column".to_string());
        }
        if let Some(h) = self.header_rows {
            for r in &self.ranges {
                let rows = crate::spec::parse_a1_range(r).map_or(0, |((a, _), (b, _))| b - a + 1);
                if rows <= h {
                    errs.push(format!(
                        "ranges: {r} holds {rows} row(s), and header_rows = '{h}' makes all of \
                         them header; a range is a table's header and the rows under it"
                    ));
                }
            }
        }

        let mut seen = HashSet::new();
        let mut seen_norm: Vec<(String, String)> = Vec::new();
        for c in &self.columns {
            if c.name.trim().is_empty() {
                errs.push("a column has an empty name".to_string());
            }
            if !seen.insert(c.name.as_str()) {
                errs.push(format!("duplicate column name `{}`", c.name));
            }
            // Two columns that differ only by case or punctuation cannot both
            // be matched under `match = 'normalized'`: whichever bound first
            // would take the other's data.
            let n = norm(&c.name);
            if let Some((other, _)) = seen_norm.iter().find(|(_, on)| *on == n) {
                if self.match_mode == MatchMode::Normalized {
                    errs.push(format!(
                        "columns `{other}` and `{}` are the same under `match = 'normalized'` \
                         (both normalise to {n:?}); rename one, or declare `match = 'exact'`",
                        c.name
                    ));
                }
            } else {
                seen_norm.push((c.name.clone(), n));
            }

            if let ArrowType::Decimal128(p, s) = c.dtype {
                if p == 0 || p > 38 {
                    errs.push(format!(
                        "column `{}`: decimal precision {p} is out of range; Arrow \
                         Decimal128 allows 1..=38",
                        c.name
                    ));
                }
                if s < 0 || s as u8 > p {
                    errs.push(format!(
                        "column `{}`: decimal scale {s} must be between 0 and the \
                         precision ({p})",
                        c.name
                    ));
                }
            }
            if let ArrowType::Timestamp(_, Some(tz)) = &c.dtype {
                if tz.as_ref() == TZ_PLACEHOLDER {
                    errs.push(format!(
                        "column `{}`: TIMESTAMP WITH TIME ZONE needs `WITH (timezone = …)`",
                        c.name
                    ));
                } else if parse_fixed_offset(tz).is_none() {
                    errs.push(format!(
                        "column `{}`: timezone {tz:?} is not a fixed offset. Use \"UTC\", \
                         \"+02:00\" or \"-0500\"; named zones are not resolved because \
                         daylight saving cannot be guessed from the value alone.",
                        c.name
                    ));
                }
            }
        }

        if self.files.is_empty() {
            errs.push(
                "no source files declared; add `WITH (files = 'exports/*.csv')`".to_string(),
            );
        }

        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    }

    /// The Arrow schema every member must produce, field for field.
    ///
    /// This is the whole contract. A spec conforms when
    /// `engine::schema_of(spec)` equals this.
    pub fn arrow_schema(&self) -> Schema {
        Schema::new(
            self.columns
                .iter()
                .map(|c| Field::new(&c.name, c.dtype.clone(), c.nullable))
                .collect::<Vec<_>>(),
        )
    }

    /// What `dataset()` returns: the declared columns, plus the provenance
    /// pair when the target asked for it.
    ///
    /// Deliberately *not* what conformance compares against. A member's spec
    /// produces the declared columns and nothing else — `_member` and `_row`
    /// are `dataset()`'s to fill, since only it knows which member a row came
    /// from — so proving a spec lands on the target must use `arrow_schema`.
    pub fn dataset_schema(&self) -> Schema {
        let mut fields: Vec<Field> =
            self.columns.iter().map(|c| Field::new(&c.name, c.dtype.clone(), c.nullable)).collect();
        if self.provenance {
            fields.push(Field::new(PROVENANCE_MEMBER, ArrowType::Utf8, false));
            fields.push(Field::new(PROVENANCE_ROW, ArrowType::Int64, false));
        }
        Schema::new(fields)
    }
}

/// The member's lock-relative path.
pub const PROVENANCE_MEMBER: &str = "_member";
/// The row's 1-based position within its member.
pub const PROVENANCE_ROW: &str = "_row";

/// Fold a header cell or column name for `match = 'normalized'`.
///
/// Case, surrounding whitespace, runs of whitespace, and the punctuation that
/// spreadsheet headers acquire and lose between exports — `Betrag (CHF)` and
/// `betrag chf` are the same column, written twice by the same accounting
/// package in different months.
///
/// Deliberately *not* folded: anything that changes meaning rather than
/// spelling. `Umsatz %` keeps its percent sign, so it never collides with
/// `Umsatz` — a column of percentages and a column of francs matching each
/// other is precisely the quiet wrong number this tool exists to refuse.
pub fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for ch in s.trim().chars() {
        let c = if ch.is_whitespace() || matches!(ch, '(' | ')' | '[' | ']' | '_' | '-' | '.' | ',' | ':' | ';') {
            ' '
        } else {
            ch
        };
        if c == ' ' {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// A list option's items: `matches`, `keys`, `na_values`, `files`, `exclude`.
///
/// Items are separated by commas and trimmed. An item that begins with `"`
/// is quoted, as a field of a CSV line is: it runs to the closing `"`, a
/// `""` inside it is one quote, and it is kept as written — its commas and
/// its outer spaces included. That is the only way to name a header cell
/// that holds a comma (`"Sales, net"`). A `"` anywhere else in an item is an
/// ordinary character (`Rohr 12"`). A quote that is not closed, or text
/// between the closing quote and the next comma, is refused: read leniently
/// it would be a different list from the one written.
fn split_list(s: &str) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        let item = rest.trim_start();
        if let Some(body) = item.strip_prefix('"') {
            let mut text = String::new();
            let mut chars = body.char_indices();
            let after = loop {
                match chars.next() {
                    None => {
                        return Err(format!(
                            "the list {s:?} opens a `\"` it never closes; a quoted item reads \
                             \"like, this\", with \"\" for a quote inside it"
                        ))
                    }
                    Some((i, '"')) => {
                        if body[i + 1..].starts_with('"') {
                            chars.next();
                            text.push('"');
                        } else {
                            break &body[i + 1..];
                        }
                    }
                    Some((_, c)) => text.push(c),
                }
            };
            let tail = after.trim_start();
            if !(tail.is_empty() || tail.starts_with(',')) {
                return Err(format!(
                    "the list {s:?} has text after the closing `\"` of {text:?}; a quoted item \
                     ends at its closing quote, and a quote inside it is written \"\""
                ));
            }
            if text.is_empty() {
                return Err(format!("the list {s:?} holds an empty quoted item"));
            }
            out.push(text);
            match tail.strip_prefix(',') {
                Some(r) => rest = r,
                None => return Ok(out),
            }
        } else {
            let (head, more) = match item.find(',') {
                Some(i) => (&item[..i], Some(&item[i + 1..])),
                None => (item, None),
            };
            let head = head.trim();
            if !head.is_empty() {
                out.push(head.to_string());
            }
            match more {
                Some(r) => rest = r,
                None => return Ok(out),
            }
        }
    }
}

/// One item as [`split_list`] reads it back: quoted when written bare it
/// would be split, trimmed or taken for a quoted item.
pub fn list_item(item: &str) -> String {
    if item.contains(',') || item.starts_with('"') || item.trim() != item {
        format!("\"{}\"", item.replace('"', "\"\""))
    } else {
        item.to_string()
    }
}

/// The text of a list option's value, ready to sit between single quotes in
/// the SQL: each item through [`list_item`], and `'` doubled.
pub fn list_literal<S: AsRef<str>>(items: &[S]) -> String {
    items.iter().map(|i| list_item(i.as_ref())).collect::<Vec<_>>().join(", ").replace('\'', "''")
}

fn literal_string(e: &Expr) -> Option<String> {
    match e {
        Expr::Value(Value::SingleQuotedString(s))
        | Expr::Value(Value::DoubleQuotedString(s))
        | Expr::Value(Value::EscapedStringLiteral(s)) => Some(s.clone()),
        Expr::Value(Value::Number(n, _)) => Some(n.clone()),
        Expr::Identifier(i) => Some(i.value.clone()),
        _ => None,
    }
}

/// SQL type -> the Arrow type a member must produce.
///
/// Only the types tdy can actually produce are accepted. A target that named
/// `INTERVAL` would parse as SQL and then be unsatisfiable by any spec, so it
/// is refused here with the list of what is available rather than failing
/// later as a conformance mismatch nobody can fix.
fn arrow_type_of(t: &SqlType) -> std::result::Result<ArrowType, String> {
    Ok(match t {
        // Unqualified string types: no promise beyond "text".
        SqlType::Text | SqlType::String(None) | SqlType::Varchar(None)
        | SqlType::Nvarchar(None) | SqlType::Clob(None) => ArrowType::Utf8,

        // A declared length is a constraint tdy does not enforce. Accepting it
        // would put a promise in the contract that nothing checks — the same
        // reason there is no `unit` keyword.
        SqlType::String(Some(_)) | SqlType::Varchar(Some(_)) | SqlType::Char(Some(_))
        | SqlType::CharVarying(Some(_)) | SqlType::Nvarchar(Some(_)) | SqlType::Clob(Some(_)) => {
            return Err(
                "a declared length is not enforced — tdy has one string type. Use TEXT."
                    .to_string(),
            )
        }
        SqlType::Char(None) | SqlType::CharVarying(None) => ArrowType::Utf8,

        SqlType::Boolean | SqlType::Bool => ArrowType::Boolean,

        SqlType::BigInt(None) | SqlType::Int64 => ArrowType::Int64,

        // Narrower integers are a range tdy would not enforce: a value of
        // 3_000_000_000 fits the Int64 it would really produce and violates
        // the INT that was declared. Silently widening is the failure this
        // module refuses everywhere else.
        SqlType::Int(_) | SqlType::Integer(_) | SqlType::SmallInt(_) | SqlType::TinyInt(_)
        | SqlType::MediumInt(_) | SqlType::BigInt(Some(_)) => {
            return Err(
                "tdy has one integer type, 64-bit, and would not enforce a narrower range. \
                 Use BIGINT."
                    .to_string(),
            )
        }

        SqlType::Double(ExactNumberInfo::None) | SqlType::DoublePrecision | SqlType::Float64 => {
            ArrowType::Float64
        }
        SqlType::Real | SqlType::Float(_) | SqlType::Double(_) => {
            return Err(
                "tdy has one floating type, 64-bit. Use DOUBLE — or DECIMAL(p,s) if the \
                 values are money, which is usually the right answer."
                    .to_string(),
            )
        }

        SqlType::Decimal(info) | SqlType::Numeric(info) | SqlType::Dec(info) => {
            let (p, s) = match info {
                ExactNumberInfo::PrecisionAndScale(p, s) => (*p, *s),
                ExactNumberInfo::Precision(p) => (*p, 0),
                // Money without a stated scale is a trap: DECIMAL alone means
                // "some precision" in every dialect and a different one in
                // each. Refusing costs the user eight characters and buys an
                // exact contract.
                ExactNumberInfo::None => {
                    return Err(
                        "DECIMAL needs an explicit precision and scale, e.g. DECIMAL(14,2). \
                         An unqualified DECIMAL means something different in every SQL \
                         dialect, and money is the wrong place to inherit a default."
                            .to_string(),
                    )
                }
            };
            if p == 0 || p > 38 {
                return Err(format!(
                    "decimal precision {p} is out of range; Arrow Decimal128 allows 1..=38"
                ));
            }
            if s > p {
                return Err(format!("decimal scale {s} is larger than its precision {p}"));
            }
            ArrowType::Decimal128(p as u8, s as i8)
        }

        SqlType::Date => ArrowType::Date32,

        SqlType::Timestamp(precision, tz) => {
            use datafusion::sql::sqlparser::ast::TimezoneInfo;
            // tdy stores microseconds. A declared precision that is not 6
            // would be a promise about resolution that nothing enforces.
            if let Some(p) = precision {
                if *p != 6 {
                    return Err(format!(
                        "TIMESTAMP({p}) is not enforced — tdy stores microseconds. \
                         Use TIMESTAMP, or TIMESTAMP(6)."
                    ));
                }
            }
            match tz {
                TimezoneInfo::None | TimezoneInfo::WithoutTimeZone => {
                    ArrowType::Timestamp(TimeUnit::Microsecond, None)
                }
                // `WITH TIME ZONE` says the values carry an offset but not
                // which one, and the offset is part of the Arrow type. The
                // dataset-level `timezone` option supplies it; without that,
                // refusing here is the only honest answer, since a spec that
                // declares an offset could otherwise never conform to
                // anything a target is able to say.
                TimezoneInfo::WithTimeZone | TimezoneInfo::Tz => {
                    ArrowType::Timestamp(TimeUnit::Microsecond, Some(TZ_PLACEHOLDER.into()))
                }
            }
        }

        other => {
            return Err(format!(
                "unsupported type {other}. A target may declare: TEXT, BOOLEAN, BIGINT, \
                 DOUBLE, DECIMAL(p,s), DATE, TIMESTAMP, TIMESTAMP WITH TIME ZONE."
            ))
        }
    })
}

/// Stands in for an offset between parsing a column's type and reading the
/// dataset-level `timezone` option, which may appear after the column list.
/// Never survives `Target::parse`: `validate()` refuses it.
const TZ_PLACEHOLDER: &str = "\u{0}pending";

#[cfg(test)]
mod tests {
    use super::*;

    /// `Result::expect_err` without requiring Target: Debug in the message.
    trait ExpectErrMsg {
        fn expect_err_msg(self, msg: &str) -> anyhow::Error;
    }
    impl ExpectErrMsg for Result<Target> {
        fn expect_err_msg(self, msg: &str) -> anyhow::Error {
            match self {
                Ok(_) => panic!("{msg}"),
                Err(e) => e,
            }
        }
    }

    fn t(sql: &str) -> Target {
        Target::parse(sql).unwrap_or_else(|e| panic!("{e:#}"))
    }

    const MIN: &str = "CREATE TABLE s (a TEXT) WITH (files = 'x.csv')";

    /// `encoding` is stored as the one name the executor knows it by, and an
    /// encoding a file states for itself is not declarable.
    #[test]
    fn a_target_can_declare_the_encoding() {
        assert_eq!(t(MIN).encoding, None);
        let named = t("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', encoding = 'Latin1')");
        assert_eq!(named.encoding.as_deref(), Some("windows-1252"));
        for (label, why) in [("klingon", "not an encoding tdy knows"), ("utf-16le", "byte order mark"), ("", "not an encoding")] {
            let sql = format!("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', encoding = '{label}')");
            let e = Target::parse(&sql).unwrap_err();
            assert!(format!("{e:#}").contains(why), "{label}: {e:#}");
        }
        let e = Target::parse("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', encoding = 'utf-8', encoding = 'gbk')")
            .unwrap_err();
        assert!(format!("{e:#}").contains("`encoding` is set more than once"), "{e:#}");
    }

    /// `sheet` names the one sheet read, as the workbook spells it: kept as
    /// written, refused empty, refused twice.
    #[test]
    fn a_target_can_declare_the_sheet() {
        assert_eq!(t(MIN).sheet, None);
        let named = t("CREATE TABLE s (a TEXT) WITH (files = 'x.xlsx', sheet = ' Umsatz 2025')");
        assert_eq!(named.sheet.as_deref(), Some(" Umsatz 2025"));
        let e = Target::parse("CREATE TABLE s (a TEXT) WITH (files = 'x.xlsx', sheet = '')").unwrap_err();
        assert!(format!("{e:#}").contains("names no sheet"), "{e:#}");
        let e = Target::parse("CREATE TABLE s (a TEXT) WITH (files = 'x.xlsx', sheet = 'a', sheet = 'b')")
            .unwrap_err();
        assert!(format!("{e:#}").contains("`sheet` is set more than once"), "{e:#}");
    }

    /// A target binds by name when any column is named other than `col_N`,
    /// or says which header cells it reads (`matches`). A draft of a
    /// headerless frame is all `col_N` and binds by position only.
    #[test]
    fn names_a_column_tells_by_name_from_positional() {
        let pos = "CREATE TABLE s (col_1 TEXT, col_2 BIGINT, col_13 DOUBLE) WITH (files = 'x.csv')";
        assert!(!t(pos).names_a_column());
        assert!(t(MIN).names_a_column());
        assert!(t("CREATE TABLE s (col_1 TEXT OPTIONS(matches = 'State')) WITH (files = 'x.csv')").names_a_column());
        assert!(t("CREATE TABLE s (col_1 TEXT, col_x TEXT) WITH (files = 'x.csv')").names_a_column());
        assert!(t("CREATE TABLE s (col_1 TEXT, col_ TEXT) WITH (files = 'x.csv')").names_a_column());
    }

    #[test]
    fn a_minimal_target_parses() {
        let g = t(MIN);
        assert_eq!(g.name, "s");
        assert_eq!(g.columns.len(), 1);
        assert_eq!(g.files, vec!["x.csv"]);
        assert!(g.columns[0].nullable, "SQL's default is nullable");
    }

    #[test]
    fn the_type_vocabulary_maps_onto_arrow() {
        let g = t("CREATE TABLE s (
            a TEXT, b BOOLEAN, c BIGINT, d DOUBLE, e DECIMAL(14,2), f DATE, g TIMESTAMP
        ) WITH (files = 'x.csv')");
        let got: Vec<ArrowType> = g.columns.iter().map(|c| c.dtype.clone()).collect();
        assert_eq!(
            got,
            vec![
                ArrowType::Utf8,
                ArrowType::Boolean,
                ArrowType::Int64,
                ArrowType::Float64,
                ArrowType::Decimal128(14, 2),
                ArrowType::Date32,
                ArrowType::Timestamp(TimeUnit::Microsecond, None),
            ]
        );
    }

    #[test]
    fn not_null_is_carried_through_to_the_schema() {
        let g = t("CREATE TABLE s (a TEXT NOT NULL, b TEXT NULL, c TEXT) WITH (files='x')");
        assert_eq!(
            g.columns.iter().map(|c| c.nullable).collect::<Vec<_>>(),
            vec![false, true, true]
        );
        let s = g.arrow_schema();
        assert!(!s.field(0).is_nullable());
        assert!(s.field(1).is_nullable());
    }

    /// Money without a scale means something different in every dialect, and
    /// inheriting a default here would be inheriting it for money.
    #[test]
    fn an_unqualified_decimal_is_refused() {
        let e = Target::parse("CREATE TABLE s (a DECIMAL) WITH (files='x')").unwrap_err();
        let m = format!("{e:#}");
        assert!(m.contains("DECIMAL(14,2)"), "unhelpful: {m}");
    }

    #[test]
    fn a_decimal_out_of_arrow_range_is_refused() {
        for bad in ["DECIMAL(0,0)", "DECIMAL(39,2)", "DECIMAL(4,7)"] {
            let sql = format!("CREATE TABLE s (a {bad}) WITH (files='x')");
            assert!(Target::parse(&sql).is_err(), "{bad} was accepted");
        }
    }

    /// The refusal has to live here, not only in the sidecar validator: a
    /// target is exactly where someone will try to write a named zone.
    #[test]
    fn a_named_timezone_is_refused_in_a_target_too() {
        // Reachable only through the struct, since the SQL surface cannot spell
        // a named zone — but validate() is the gate for both routes.
        let mut g = t(MIN);
        g.columns[0].dtype =
            ArrowType::Timestamp(TimeUnit::Microsecond, Some("Europe/Zurich".into()));
        let errs = g.validate().unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("daylight saving")),
            "{errs:?}"
        );
    }

    /// The offset is part of the Arrow type, so a target has to be able to
    /// say it — otherwise a spec that declares one could never conform to
    /// anything a target can express, and the refusal would point at a dead
    /// end.
    #[test]
    fn a_zoned_timestamp_needs_and_accepts_a_declared_offset() {
        let e = Target::parse("CREATE TABLE s (a TIMESTAMPTZ) WITH (files='x')").unwrap_err();
        assert!(format!("{e:#}").contains("timezone = "), "{e:#}");

        let g = t("CREATE TABLE s (a TIMESTAMPTZ) WITH (files='x', timezone='+02:00')");
        assert_eq!(
            g.columns[0].dtype,
            ArrowType::Timestamp(TimeUnit::Microsecond, Some("+02:00".into()))
        );
        // …and a named zone is refused here exactly as in a sidecar.
        let e = Target::parse(
            "CREATE TABLE s (a TIMESTAMPTZ) WITH (files='x', timezone='Europe/Zurich')",
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("daylight saving"), "{e:#}");
    }

    /// A declared precision tdy does not honour is a promise in the contract
    /// that nothing checks.
    #[test]
    fn a_timestamp_precision_other_than_microseconds_is_refused() {
        assert!(Target::parse("CREATE TABLE s (a TIMESTAMP(3)) WITH (files='x')").is_err());
        assert!(Target::parse("CREATE TABLE s (a TIMESTAMP(6)) WITH (files='x')").is_ok());
    }

    /// Silently widening a declared type is the same failure as silently
    /// widening a value: the contract says one thing and tdy does another.
    #[test]
    fn types_tdy_would_not_enforce_are_refused_with_the_spelling_that_works() {
        for (bad, needle) in [
            ("SMALLINT", "BIGINT"),
            ("INT", "BIGINT"),
            ("INTEGER", "BIGINT"),
            ("REAL", "DOUBLE"),
            ("FLOAT(24)", "DOUBLE"),
            ("VARCHAR(50)", "TEXT"),
            ("CHAR(3)", "TEXT"),
        ] {
            let sql = format!("CREATE TABLE s (a {bad}) WITH (files='x')");
            let e = Target::parse(&sql)
                .expect_err_msg(&format!("{bad} was silently accepted"));
            assert!(format!("{e:#}").contains(needle), "{bad}: {e:#}");
        }
        // The unqualified spellings are fine — they promise nothing extra.
        for good in ["TEXT", "VARCHAR", "BIGINT", "DOUBLE", "DOUBLE PRECISION"] {
            let sql = format!("CREATE TABLE s (a {good}) WITH (files='x')");
            assert!(Target::parse(&sql).is_ok(), "{good} was refused");
        }
    }

    #[test]
    fn an_unsupported_type_names_what_is_available() {
        let e = Target::parse("CREATE TABLE s (a INTERVAL) WITH (files='x')").unwrap_err();
        let m = format!("{e:#}");
        assert!(m.contains("DECIMAL(p,s)"), "{m}");
    }

    #[test]
    fn a_target_needs_source_files() {
        let e = Target::parse("CREATE TABLE s (a TEXT)").unwrap_err();
        assert!(format!("{e:#}").contains("files"));
    }

    #[test]
    fn duplicate_column_names_are_refused() {
        let e = Target::parse("CREATE TABLE s (a TEXT, a TEXT) WITH (files='x')").unwrap_err();
        assert!(format!("{e:#}").contains("duplicate"));
    }

    /// Under normalized matching these are one column, so a file's header cell
    /// could bind to either — whichever won would take the other's data.
    #[test]
    fn columns_colliding_under_normalization_are_refused() {
        let e = Target::parse("CREATE TABLE s (\"Betrag CHF\" TEXT, \"betrag (chf)\" TEXT) \
                               WITH (files='x')")
            .unwrap_err();
        assert!(format!("{e:#}").contains("normalized"), "{e:#}");
        // …and are fine when the user has asked for exact matching.
        assert!(Target::parse(
            "CREATE TABLE s (\"Betrag CHF\" TEXT, \"betrag (chf)\" TEXT) \
             WITH (files='x', match='exact')"
        )
        .is_ok());
    }

    #[test]
    fn options_are_parsed_and_unknown_ones_are_refused() {
        let g = t("CREATE TABLE s (a TEXT) WITH (
            files = '2025-*.csv, 2025-*.xlsx',
            exclude = '*-entwurf.csv',
            match = 'exact',
            date_order = 'dmy',
            verify = 'head')");
        assert_eq!(g.files, vec!["2025-*.csv", "2025-*.xlsx"]);
        assert_eq!(g.exclude, vec!["*-entwurf.csv"]);
        assert_eq!(g.match_mode, MatchMode::Exact);
        assert_eq!(g.date_order, Some(DateOrder::Dmy));
        assert_eq!(g.verify, Verify::Head);

        let e = Target::parse("CREATE TABLE s (a TEXT) WITH (files='x', colour='red')")
            .unwrap_err();
        assert!(format!("{e:#}").contains("Known options"));
        let e = Target::parse("CREATE TABLE s (a TEXT) WITH (files='x', date_order='xyz')")
            .unwrap_err();
        assert!(format!("{e:#}").contains("dmy"));
    }

    /// A target file whose second half was silently ignored is the quietest
    /// possible way to query something other than what the file says. That
    /// applies to *any* extra statement, not only a second CREATE TABLE —
    /// tdy does not execute SQL from a target, so anything else would vanish.
    #[test]
    fn anything_other_than_the_one_declaration_is_refused() {
        for extra in [
            "CREATE TABLE b (y TEXT) WITH (files='2');",
            "DROP TABLE other;",
            "ALTER TABLE s ADD COLUMN b TEXT;",
            "SELECT 1;",
        ] {
            let sql = format!("CREATE TABLE s (a TEXT) WITH (files='1'); {extra}");
            let e = Target::parse(&sql)
                .expect_err_msg(&format!("a trailing `{extra}` was silently dropped"));
            assert!(format!("{e:#}").contains("exactly one CREATE TABLE"), "{extra}: {e:#}");
        }
        // A statement that is not a declaration at all.
        let e = Target::parse("SELECT 1;").unwrap_err();
        assert!(format!("{e:#}").contains("must be a CREATE TABLE"), "{e:#}");
    }

    /// A table-level constraint was being dropped in silence while the
    /// identical column-level clause was refused.
    #[test]
    fn table_level_constraints_are_refused_like_column_level_ones() {
        for c in [
            "UNIQUE (a)",
            "PRIMARY KEY (a)",
            "CHECK (a <> '')",
            "FOREIGN KEY (a) REFERENCES o(z)",
        ] {
            let sql = format!("CREATE TABLE s (a TEXT, {c}) WITH (files='x')");
            let e = Target::parse(&sql)
                .expect_err_msg(&format!("`{c}` was silently accepted and dropped"));
            assert!(format!("{e:#}").contains("not enforced"), "{c}: {e:#}");
        }
    }

    /// A CTAS body would be computed, not declared, and tdy does not execute
    /// SQL from a target — so it must not look like it worked.
    #[test]
    fn a_computed_table_is_refused() {
        let e = Target::parse(
            "CREATE TABLE s (a TEXT) WITH (files='x') AS SELECT 1",
        );
        // Depending on the dialect this may fail to parse or parse with a
        // query; either way it must not succeed.
        assert!(e.is_err(), "a CTAS target was accepted");
    }

    /// SQL folds unquoted identifiers, and so does tdy's own column naming.
    /// A target written the natural way — copying the spelling off the
    /// spreadsheet — has to fold too, or it could never match.
    #[test]
    fn unquoted_identifiers_fold_like_sql_and_quoted_ones_do_not() {
        let g = t("CREATE TABLE Sales (Betrag DECIMAL(14,2), \"Betrag CHF\" TEXT) \
                   WITH (files='x', match='exact')");
        assert_eq!(g.name, "sales");
        assert_eq!(g.columns[0].name, "betrag", "an unquoted identifier kept its case");
        assert_eq!(g.columns[1].name, "Betrag CHF", "a quoted identifier lost its case");
    }

    /// A hand-written, merge-conflict-prone file that sets one option twice is
    /// a contradiction, and last-one-wins would resolve it silently.
    #[test]
    fn an_option_set_twice_is_refused_but_lists_may_repeat() {
        let e = Target::parse(
            "CREATE TABLE s (a TEXT) WITH (files='x', date_order='dmy', date_order='mdy')",
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("more than once"), "{e:#}");

        let g = t("CREATE TABLE s (a TEXT) WITH (files='a.csv', files='b.csv')");
        assert_eq!(g.files, vec!["a.csv", "b.csv"]);
    }

    #[test]
    fn a_constraint_is_refused_rather_than_half_enforced() {
        let e = Target::parse("CREATE TABLE s (a TEXT UNIQUE) WITH (files='x')").unwrap_err();
        assert!(format!("{e:#}").contains("not enforced"), "{e:#}");
    }

    #[test]
    fn normalization_folds_spelling_but_not_meaning() {
        assert_eq!(norm("Betrag (CHF)"), norm("betrag chf"));
        assert_eq!(norm("  Betrag   CHF "), "betrag chf");
        assert_eq!(norm("Umsatz_2025"), "umsatz 2025");
        assert_eq!(norm("Grüße"), "grüße");
        // The one that matters: a percentage is not an amount.
        assert_ne!(norm("Umsatz %"), norm("Umsatz"));
    }

    #[test]
    fn the_schema_is_the_contract() {
        let g = t("CREATE TABLE s (m DATE NOT NULL, v DECIMAL(14,2) NOT NULL) WITH (files='x')");
        let s = g.arrow_schema();
        assert_eq!(s.fields().len(), 2);
        assert_eq!(s.field(0).name(), "m");
        assert_eq!(s.field(0).data_type(), &ArrowType::Date32);
        assert_eq!(s.field(1).data_type(), &ArrowType::Decimal128(14, 2));
    }

    #[test]
    fn round_is_declarable_on_a_decimal_column_only_and_only_half_away() {
        let t = Target::parse(
            "CREATE TABLE t (a DECIMAL(14,2) OPTIONS(round = 'half_away'), b DECIMAL(14,2)) WITH (files = '*.csv')",
        )
        .unwrap();
        assert!(t.columns[0].round);
        assert!(!t.columns[1].round);

        let e = Target::parse("CREATE TABLE t (a TEXT OPTIONS(round = 'half_away')) WITH (files = '*.csv')")
            .expect_err("only a decimal rounds");
        assert!(format!("{e:#}").contains("DECIMAL"), "{e:#}");

        let e = Target::parse("CREATE TABLE t (a DECIMAL(14,2) OPTIONS(round = 'banker')) WITH (files = '*.csv')")
            .expect_err("one mode");
        assert!(format!("{e:#}").contains("half_away"), "{e:#}");
    }

    /// `pointer` says where in a bound JSON value the column's value
    /// lives: parsed beside `matches`, refused unless it is an RFC 6901
    /// pointer, refused when said twice.
    #[test]
    fn pointer_is_declarable_once_and_must_be_a_pointer() {
        let g = t("CREATE TABLE s (sell BIGINT OPTIONS(matches = 'games', pointer = '/nh/sellPrice/value'), \
                   id TEXT) WITH (files = '*.json')");
        assert_eq!(g.columns[0].pointer.as_deref(), Some("/nh/sellPrice/value"));
        assert_eq!(g.columns[0].matches, ["games"]);
        assert_eq!(g.columns[1].pointer, None);
        for (ddl, want) in [
            ("a TEXT OPTIONS(pointer = 'nh/x')", "must start with `/`"),
            ("a TEXT OPTIONS(pointer = '')", "must start with `/`"),
            ("a TEXT OPTIONS(pointer = '/x', pointer = '/y')", "pointer is set more than once"),
            ("a TEXT OPTIONS(pointer = '/x') OPTIONS(pointer = '/x')", "pointer is set more than once"),
        ] {
            let e = Target::parse(&format!("CREATE TABLE s ({ddl}) WITH (files = '*.json')")).expect_err(ddl);
            assert!(format!("{e:#}").contains(want), "{ddl}: {e:#}");
        }
    }

    /// `year_pivot` and `epoch` declare a reading of a DATE or TIMESTAMP
    /// column: parsed, refused anywhere else, refused when said twice.
    #[test]
    fn year_pivot_and_epoch_are_declarable_on_a_date_column_only_and_once() {
        let g = t("CREATE TABLE s (a DATE OPTIONS(year_pivot = '30'), b TIMESTAMP OPTIONS(epoch = 'excel_days'), \
                   c DATE OPTIONS(epoch = 'milliseconds'), d DATE) WITH (files = '*.csv')");
        assert_eq!(g.columns[0].year_pivot, Some(30));
        assert_eq!(g.columns[1].epoch, Some(crate::spec::EpochUnit::ExcelDays));
        assert_eq!(g.columns[2].epoch, Some(crate::spec::EpochUnit::Milliseconds));
        assert_eq!((g.columns[3].year_pivot, g.columns[3].epoch), (None, None));
        assert_eq!(t("CREATE TABLE s (a DATE OPTIONS(year_pivot = '100')) WITH (files = 'x')").columns[0].year_pivot, Some(100));
        assert_eq!(t("CREATE TABLE s (a DATE OPTIONS(year_pivot = '0')) WITH (files = 'x')").columns[0].year_pivot, Some(0));
        assert_eq!(t("CREATE TABLE s (a DATE OPTIONS(year_pivot = 30)) WITH (files = 'x')").columns[0].year_pivot, Some(30));

        for (ddl, want) in [
            ("a TEXT OPTIONS(year_pivot = '30')", "year_pivot only applies to a DATE or TIMESTAMP column"),
            ("a BIGINT OPTIONS(epoch = 'excel_days')", "epoch only applies to a DATE or TIMESTAMP column"),
            ("a DATE OPTIONS(year_pivot = '30', year_pivot = '40')", "year_pivot is set more than once"),
            ("a DATE OPTIONS(epoch = 'seconds') OPTIONS(epoch = 'seconds')", "epoch is set more than once"),
            ("a DATE OPTIONS(year_pivot = '101')", "out of range"),
            ("a DATE OPTIONS(year_pivot = 'soon')", "out of range"),
            ("a DATE OPTIONS(year_pivot = ' 30')", "out of range"),
            ("a DATE OPTIONS(year_pivot = '+30')", "out of range"),
            ("a DATE OPTIONS(year_pivot = '030')", "out of range"),
            ("a DATE OPTIONS(epoch = 'days')", "excel_days"),
            ("a DATE OPTIONS(epoch = 'excel_days', year_pivot = '30')", "two different readings"),
        ] {
            let e = Target::parse(&format!("CREATE TABLE s ({ddl}) WITH (files = '*.csv')"))
                .expect_err(ddl);
            assert!(format!("{e:#}").contains(want), "{ddl}: {e:#}");
        }
    }

    /// `plans` says where a member's plan is kept. It is a fact about
    /// storage, not meaning: switching it must void no proof, so it is not
    /// part of `target_hash`. Anything else is refused, not widened.
    #[test]
    fn plans_parses_is_refused_otherwise_and_is_not_part_of_the_hash() {
        assert_eq!(t(MIN).plans, PlanStore::Sidecars, "the default is what tdy always did");
        let lock = t("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', plans = 'lock')");
        assert_eq!(lock.plans, PlanStore::Lock);
        let side = t("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', plans = 'sidecars')");
        assert_eq!(side.plans, PlanStore::Sidecars);
        assert_eq!(crate::lockfile::target_hash(&lock), crate::lockfile::target_hash(&t(MIN)));
        assert_eq!(crate::lockfile::target_hash(&side), crate::lockfile::target_hash(&t(MIN)));
        for bad in ["sidecar", "LOCKFILE", "", "both"] {
            let e = Target::parse(&format!("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', plans = '{bad}')"))
                .expect_err(bad);
            let msg = format!("{e:#}");
            assert!(msg.contains("plans") && msg.contains("'sidecars'") && msg.contains("'lock'"), "{bad}: {msg}");
        }
        let twice = Target::parse("CREATE TABLE s (a TEXT) WITH (files = 'x.csv', plans = 'lock', plans = 'lock')")
            .expect_err("twice");
        assert!(format!("{twice:#}").contains("more than once"), "{twice:#}");
    }
}
