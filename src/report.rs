//! Fitting a pile, as data.
//!
//! The orchestration that used to live inside the CLI — plan each member,
//! reuse fresh sidecars, carry acceptances, write the lock only when the
//! whole pile fits — now returns a [`PileReport`], and the CLI's text output
//! is just one renderer of it. That is what makes a `--json` flag, an MCP
//! tool and a TUI three views of one answer instead of three orchestrations
//! that can disagree.
//!
//! The report is complete even when the pile fails: a member that cannot fit
//! appears with its problems structured (`kind`, `column`, `want`, `tried`,
//! the remedy), because for a machine caller the *failure* is the useful
//! output — each problem is an edit it can make.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::config::Config;
use crate::fit::{FitError, Gap};
use crate::member::MemberRef;
use crate::lockfile::{self, Lock, Member};
use crate::spec::{Extraction, InferenceMethod, ParseSpec, RowWindow};
use crate::target::{PlanStore, Target};

/// The rows a block member is, as a person counts them — physical lines of
/// a text file (1-based, inclusive), or the sheet's own A1 rows for a block
/// of a sheet, whose window counts rows of the used range — and the sheet
/// they are counted in when the member's name does not carry it. `None`
/// for a member the split did not make.
fn unit_rows(u: &Unit) -> (Option<(u64, u64)>, Option<String>) {
    if let Some(r) = &u.declared {
        let rows = crate::spec::parse_a1_range(&r.a1).ok().map(|((a, _), (b, _))| (u64::from(a) + 1, u64::from(b) + 1));
        return (rows, Some(r.sheet.clone()));
    }
    let Some(w) = u.window else { return (None, None) };
    match (&u.region_sheet, u.used_start_row) {
        (None, _) => (Some((w.start + 1, w.end)), None),
        (Some(s), Some(r0)) => (
            Some((r0 + w.start + 1, r0 + w.end)),
            if u.member.sheet.is_none() { Some(s.clone()) } else { None },
        ),
        // A sheet block whose used range the split did not report: no rows
        // rather than rows of the wrong origin.
        (Some(_), None) => (None, None),
    }
}

/// The region window a fitted spec's extraction carries, if any — `None`
/// for a whole-file/whole-sheet member and for a workbook region (which
/// carries its ordinal on the `Excel` arm, not a `RowWindow`).
fn spec_window(spec: &ParseSpec) -> Option<RowWindow> {
    match &spec.extraction {
        Extraction::Delimited { region, .. } => *region,
        _ => None,
    }
}

#[derive(Debug, Default, Serialize)]
pub struct PileReport {
    pub target: String,
    pub target_file: String,
    pub declared_columns: usize,
    pub members: Vec<MemberReport>,
    /// Members that fit (including those waiting on review).
    pub fitted: usize,
    pub failed: usize,
    pub needs_review: usize,
    /// Path of the written lock; absent on failure or `--dry-run`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_written: Option<String>,
    pub dry_run: bool,
    /// What the target declares, column by column — so a report is
    /// readable without the `.tdy.sql` beside it, and a pile view can put
    /// each member's binding under the column it supplies.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<TargetColumnReport>,
    /// How the directory disagrees with the lock that existed *before* this
    /// fit (`lockfile::drift`'s messages). Empty when there was no lock, or
    /// when this fit wrote a fresh one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drift: Vec<String>,
    /// For a `plans = 'lock'` target: how many members' plans the lock
    /// holds (or, in a dry run, would hold), and how many distinct plans
    /// they share.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_plans: Option<LockPlans>,
    /// What `--prune-sidecars` did, when it was asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pruned: Option<Pruned>,
}

/// Plans held in the lock, counted.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LockPlans {
    pub members: usize,
    pub specs: usize,
}

/// `tdy fit --prune-sidecars`, counted: sidecars whose plan the lock now
/// records identically and which were removed; and the ones kept, because
/// a person wrote them or because the plan this fit proved differs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Pruned {
    pub moved: usize,
    pub kept_manual: usize,
    pub kept_differs: usize,
}

/// One declared column of the target, as the report carries it.
#[derive(Debug, Clone, Serialize)]
pub struct TargetColumnReport {
    pub name: String,
    /// The SQL spelling of the declared type (`DECIMAL(14,2)`).
    pub dtype: String,
    pub nullable: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<String>,
    pub if_missing_null: bool,
}

#[derive(Debug, Serialize)]
pub struct MemberReport {
    /// The member's file, relative to the target.
    pub path: String,
    /// One sheet of that file, when the workbook contributed several
    /// members. `name()` is what the text shows and what `--accept` takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// One of several tables stacked in the file or sheet, counted from 1
    /// in file order — `None` is the whole file or sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<u32>,
    /// The raw physical line window this member reads, when it is a
    /// `Delimited` region (`report.csv#2`) rather than a whole file or
    /// sheet — read from the fitted spec, not re-derived, so it always
    /// agrees with what actually executes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<RowWindow>,
    /// The block this member is, when its file or sheet was split — 1-based
    /// and inclusive, as a person counts: physical lines of a text file, the
    /// sheet's own A1 rows for a sheet. Set from the split itself for every
    /// block member, fitted or refused, dry run or not, so a member with no
    /// spec yet still says which rows it is (`window` stays the executed
    /// spec's own).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<(u64, u64)>,
    /// The sheet `rows` are counted in, when the member is a block of a
    /// sheet its name does not carry (the one sheet of a workbook, split).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows_sheet: Option<String>,
    /// The cells this member is, when the target declares them (`ranges`):
    /// `rows` then counts their rows, and they need not span the sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    pub status: MemberStatus,
    /// Where the plan came from: heuristic | llm | manual | existing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Declared column -> the file column that supplies it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceBinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    pub accepted: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<Problem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<ProposalReport>,
    /// The member's plan is held in the lock's spec table (or, in a dry
    /// run, would be): there is no sidecar to open, and writing one
    /// overrides the lock's plan for this member.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_lock: bool,
}

impl MemberReport {
    pub fn name(&self) -> String {
        crate::member::MemberRef { path: self.path.clone(), sheet: self.sheet.clone(), region: self.region }
            .name()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberStatus {
    /// Fits, and (if it needed a judgement) that judgement is accepted.
    Fits,
    /// Fits mechanically, but a judgement in it awaits a human.
    NeedsReview,
    /// One or more declared columns cannot be supplied.
    Gaps,
    /// A hand-written spec that no longer produces the target.
    Contradicts,
    /// Could not be read, framed, or executed.
    Error,
}

#[derive(Debug, Serialize)]
pub struct SourceBinding {
    pub column: String,
    pub source: String,
    /// Where inside `source`'s JSON value the column is read, when the
    /// member's spec opens it with a `pointer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
    /// `header` or `cells` when the column is one an `unpivot` makes: it has
    /// no file column, and `source` is then a description, not a header cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unpivot: Option<&'static str>,
    /// `file_name`, `file_stem`, `sheet`, `path` or `region` when the column
    /// is one a `source_name` transform makes from where the member is, and
    /// `section_labels` when it is the file's section labels; `source` is
    /// then a description too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_name: Option<&'static str>,
}

/// One reason a member does not fit, with every field a caller could act on.
#[derive(Debug, Serialize)]
pub struct Problem {
    /// no_candidate | long_form | wide | ambiguous | untypable | ambiguous_separator |
    /// ambiguous_format | collides | nothing_at_pointer | ambiguous_frame | contradicts | error
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// The full human-readable report, remedy included.
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
    /// Names that were looked for (no_candidate).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<String>,
    /// The file's own header (no_candidate).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub header: Vec<String>,
    /// Competing readings (ambiguous, ambiguous_frame).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// The sidecar field that settles an ambiguous frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The file column whose *values* are this declared column (long_form).
    /// Carried structurally, not only in `message`, so a remedy menu built
    /// from `kind` never offers the `matches` binding the prose warns against.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_form: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProposalReport {
    pub column: String,
    pub want: String,
    /// (the file's spelling, why it is a candidate)
    pub candidates: Vec<(String, String)>,
    /// Pasteable SQL.
    pub message: String,
}

/// The problems of one `FitError`, as a JSON value — for callers reporting a
/// single file rather than a pile.
pub fn problems_json(e: &FitError) -> serde_json::Value {
    serde_json::to_value(problems_of_error(e)).unwrap_or_default()
}

#[derive(Default)]
pub struct FitOpts<'a> {
    pub dry_run: bool,
    pub accept: &'a [PathBuf],
    pub propose: bool,
    /// Where to send progress while the pile is being fitted. `None` for a
    /// caller that only wants the answer.
    pub progress: Option<crate::progress::Sink>,
    /// When set (the MCP server), every member the target's globs resolve to
    /// must itself resolve under this directory. Globs are joined relative to
    /// the target's directory, so `files = '../…'` reaches outside the served
    /// tree — and a fit *writes* (sidecars beside members, then the lock), so
    /// an unconfined fit would write outside the root, not just read.
    pub root: Option<&'a Path>,
    /// `--prune-sidecars`: on a `plans = 'lock'` target, move each
    /// tool-written sidecar whose plan this fit proves identically into the
    /// lock, and delete the file — after the lock is written, never before.
    pub prune_sidecars: bool,
}

fn problem_of_gap(g: &Gap) -> Problem {
    let message = g.message();
    let base = Problem {
        kind: String::new(),
        column: Some(g.column().to_string()),
        message,
        want: None,
        tried: Vec::new(),
        header: Vec::new(),
        choices: Vec::new(),
        field: None,
        long_form: None,
    };
    match g {
        Gap::NoCandidate { want, tried, header, long_form, .. } => Problem {
            kind: if long_form.is_some() { "long_form" } else { "no_candidate" }.into(),
            want: Some(want.clone()),
            tried: tried.clone(),
            header: header.clone(),
            long_form: long_form.as_deref().map(str::to_string),
            ..base
        },
        Gap::Wide { .. } => Problem { kind: "wide".into(), ..base },
        Gap::Sections { .. } => Problem { kind: "sections".into(), ..base },
        Gap::Ambiguous { candidates, .. } => Problem {
            kind: "ambiguous".into(),
            choices: candidates.iter().map(|(i, n)| format!("{n} (column {})", i + 1)).collect(),
            ..base
        },
        Gap::Untypable { want, source, .. } => Problem {
            kind: "untypable".into(),
            want: Some(want.clone()),
            choices: vec![source.clone()],
            ..base
        },
        Gap::AmbiguousSeparator { source, .. } => Problem {
            kind: "ambiguous_separator".into(),
            choices: vec![source.clone()],
            ..base
        },
        Gap::AmbiguousFormat { formats, source, .. } => Problem {
            kind: "ambiguous_format".into(),
            choices: formats.clone(),
            field: Some(source.clone()),
            ..base
        },
        Gap::NothingAtPointer { want, source, pointer, .. } => Problem {
            kind: "nothing_at_pointer".into(),
            want: Some(want.clone()),
            choices: vec![source.clone()],
            field: Some(pointer.clone()),
            ..base
        },
        Gap::Collides { other, source, .. } => Problem {
            kind: "collides".into(),
            choices: vec![other.clone(), source.clone()],
            ..base
        },
    }
}

fn problems_of_error(e: &FitError) -> Vec<Problem> {
    match e {
        FitError::Gaps(gaps) => gaps.iter().map(problem_of_gap).collect(),
        FitError::AmbiguousFrame { what, field, choices } => vec![Problem {
            kind: "ambiguous_frame".into(),
            column: None,
            message: format!("{e}"),
            want: Some(what.clone()),
            tried: Vec::new(),
            header: Vec::new(),
            // Each the sidecar setting that would choose it, usable as written.
            choices: choices.iter().map(|c| crate::fit::frame_setting(field, c)).collect(),
            field: Some(field.clone()),
            long_form: None,
        }],
        other => vec![Problem {
            kind: "error".into(),
            column: None,
            message: format!("{other}"),
            want: None,
            tried: Vec::new(),
            header: Vec::new(),
            choices: Vec::new(),
            field: None,
            long_form: None,
        }],
    }
}

fn proposals_for(
    path: &Path,
    range: Option<&crate::fit::DeclaredRange>,
    target: &Target,
    limits: crate::config::Limits,
) -> Vec<ProposalReport> {
    let Ok(proposals) = crate::fit::propose_in(path, range, target, limits) else {
        return Vec::new();
    };
    proposals
        .iter()
        .map(|p| {
            let existing: Vec<String> = target
                .columns
                .iter()
                .find(|c| c.name == p.column)
                .map(|c| {
                    std::iter::once(c.name.clone()).chain(c.matches.iter().cloned()).collect()
                })
                .unwrap_or_default();
            ProposalReport {
                column: p.column.clone(),
                want: p.want.clone(),
                candidates: p.candidates.clone(),
                message: p.message(&existing),
            }
        })
        .collect()
}

/// One member the pile expanded to, before it is fitted: who it is, what
/// the expansion knows about it, and the block window it reads.
#[derive(Debug, Clone)]
pub struct Unit {
    pub member: MemberRef,
    /// Facts about the expansion, copied into the member's spec notes.
    pub notes: Vec<String>,
    /// The block this member is, when its file or sheet was split.
    pub window: Option<RowWindow>,
    /// What the *split* itself asks a person to rule on, before the spec's
    /// own review reasons are added.
    pub review: Option<String>,
    /// The runs the split discarded, structurally rather than as prose — a
    /// member that ends up reusing a *whole-file* spec has to say the same
    /// facts the other way round, since that spec reads those lines.
    pub dropped: Vec<crate::engine::DroppedRun>,
    /// Those of `dropped` shaped like the blocks that were kept: `review`'s
    /// own subject.
    pub shaped: Vec<crate::engine::DroppedRun>,
    /// The sheet the split read, when the file is a workbook: the member's
    /// own sheet, a single-sheet workbook's only one, or the one sheet of
    /// several that fits. `fit_region` and the reused-sidecar check read
    /// the same sheet the split did.
    pub region_sheet: Option<String>,
    /// The 0-based sheet row `region_sheet`'s used range starts at, from
    /// the split itself: what turns a window into the sheet's own A1 rows.
    pub used_start_row: Option<u64>,
    /// The declared range this member is (`ranges` in the target): no split
    /// ran, and `window` is unset.
    pub declared: Option<crate::fit::DeclaredRange>,
}

impl Unit {
    /// The notes for a member whose spec reads the whole file although the
    /// split gave this unit a window: the runs are still named, but as lines
    /// this spec *does* read rather than as lines nothing reads.
    fn whole_file_notes(&self) -> Vec<String> {
        let mut ns: Vec<String> =
            self.notes.iter().filter(|n| !is_dropped_note(n) && !n.starts_with(SEVERAL_SHEETS)).cloned().collect();
        ns.extend(self.dropped.iter().map(read_anyway_note));
        ns
    }

    /// And the question that spec is asked instead. The gate does not move:
    /// a whole-file read over a run shaped like the block is a judgement,
    /// just the opposite one from "were those lines data?".
    fn whole_file_reason(&self) -> Option<String> {
        (!self.shaped.is_empty()).then(|| {
            format!(
                "this spec reads the whole file including {} — accept only if that is intended",
                self.shaped
                    .iter()
                    .map(|d| format!("a table-shaped run at lines {}–{}", d.start + 1, d.end))
                    .collect::<Vec<_>>()
                    .join(" and ")
            )
        })
    }
}

/// Which sheet a unit's split at blank rows reads.
enum SheetHint {
    /// Whatever the file itself says: its one sheet, or the member's own.
    Ask,
    /// This sheet, though the member stays plain.
    Read(String),
    /// No split at all: the file is refused by `fit`, and a block of some
    /// other sheet must not fit in its place.
    NoSplit,
}

/// The members a pile's files resolve to, in lock order: a workbook whose
/// sheets fit becomes one unit per fitting sheet, everything else is one
/// unit for the file; a unit whose file or sheet holds several tables
/// stacked at blank rows then becomes one region unit per table.
/// `exclude`'s exact member references (`file#sheet`, `file#N`,
/// `file#sheet#N`) apply here, after expansion — the only place they can,
/// since before it the members do not exist yet.
///
/// Discovery runs on every fit and is never read back from the previous
/// lock: membership comes from the fit and is what the lock records.
pub fn expand_units(
    rels: &[String],
    target: &Target,
    dir: &Path,
    limits: crate::config::Limits,
    excluded_files: &[(String, String)],
) -> Result<Vec<Unit>> {
    // (member, notes, the sheet a plain member's split should read)
    let mut sheet_units: Vec<(MemberRef, Vec<String>, SheetHint)> = Vec::new();
    let mut ranged: Vec<(usize, Vec<Unit>)> = Vec::new();
    for rel in rels {
        let p = dir.join(rel);
        // Declared ranges are the members of a workbook: one each, in the
        // order listed, or the plain file when there is one. No discovery
        // and no split; a workbook that cannot hold them is refused by
        // `fit`, by name.
        match crate::fit::declared_ranges(&p, target, limits) {
            Some(crate::fit::DeclaredRanges::Read(rs)) => {
                let units = rs.iter().map(|r| range_unit(rel, &p, r, &rs, limits)).collect();
                ranged.push((sheet_units.len(), units));
                continue;
            }
            Some(crate::fit::DeclaredRanges::Refused(_)) => {
                sheet_units.push((MemberRef::file(rel.clone()), Vec::new(), SheetHint::NoSplit));
                continue;
            }
            None => {}
        }
        // A declared sheet is the only one read: no discovery, no expansion.
        // A workbook that lacks it is split nowhere — its own sheet, split,
        // could fit as a block and stand in for the one declared — and
        // `fit` refuses it by name.
        match crate::fit::declared_sheet(&p, target, limits) {
            Some(crate::fit::DeclaredSheet::Read(s)) => {
                sheet_units.push((MemberRef::file(rel.clone()), Vec::new(), SheetHint::Read(s)));
                continue;
            }
            Some(crate::fit::DeclaredSheet::Absent(_)) => {
                sheet_units.push((MemberRef::file(rel.clone()), Vec::new(), SheetHint::NoSplit));
                continue;
            }
            None => {}
        }
        match crate::fit::discover_sheets(&p, target, limits) {
            Ok(Some(d)) if d.fitting.len() >= 2 => {
                let note = expansion_note(&d);
                for sheet in &d.fitting {
                    sheet_units.push((MemberRef::sheet(rel.clone(), sheet.clone()), vec![note.clone()], SheetHint::Ask));
                }
            }
            // One sheet of several fits: the member stays plain (`fit`
            // eliminates the others), but its split must read that sheet —
            // without a name, no split ran at all and the sheet's banner
            // was read as data.
            Ok(Some(d)) if d.fitting.len() == 1 => {
                sheet_units.push((MemberRef::file(rel.clone()), Vec::new(), SheetHint::Read(d.fitting[0].clone())))
            }
            // No sheet fits outright and exactly one holds a table that
            // passes the gates with a question attached (a `total` line
            // discarded beside it, or several blocks): that sheet is read,
            // and the split below gives the member its windows and their
            // reviews. Refusing it left a workbook whose only table needs
            // one ruling with no member to rule on. Two such sheets stay a
            // refusal: nothing says which is meant.
            Ok(Some(d)) if d.fitting.is_empty() && d.reviewable.len() == 1 => {
                let sheet = d.reviewable[0].clone();
                let note = format!(
                    "{ONLY_SHEET}{sheet:?}, one of {} sheets — that sheet is read, and its \
                     reading waits on review",
                    d.total
                );
                sheet_units.push((MemberRef::file(rel.clone()), vec![note], SheetHint::Read(sheet)))
            }
            // Several such sheets: the refusal below is of the sniffer's
            // sheet read whole, and would not otherwise say that tables
            // were found.
            Ok(Some(d)) if d.fitting.is_empty() && d.reviewable.len() >= 2 => {
                let note = format!(
                    "{SEVERAL_SHEETS}{} each hold a table that passes the gates with a review — \
                     nothing says which is meant, so none is read. Declare the one that is this \
                     dataset in the target: WITH (…, sheet = '<name>')",
                    d.reviewable.iter().map(|s| format!("sheet {s:?}")).collect::<Vec<_>>().join(" and ")
                );
                sheet_units.push((MemberRef::file(rel.clone()), vec![note], SheetHint::Ask))
            }
            // One fitting sheet, none, a non-workbook, or an unreadable
            // file: a plain member, and `plan` says what is wrong.
            _ => sheet_units.push((MemberRef::file(rel.clone()), Vec::new(), SheetHint::Ask)),
        }
    }

    // Regions: ask every unit so far (plain or sheet) whether its file or
    // sheet is really several tables stacked at blank rows. A plain unit
    // that happens to be a single-sheet workbook still needs that sheet
    // named for `regions_of` to read the right thing, even though the
    // member itself stays plain (`book.xlsx#2`, never `book.xlsx#Data#2` —
    // only a sheet that was itself expanded into a member gets `#Sheet#N`).
    let mut units: Vec<Unit> = Vec::new();
    // Members stay in the order the files were matched in, whichever way
    // each file became members.
    let mut ranged = ranged.into_iter().peekable();
    let mut take_ranged = |before: usize, units: &mut Vec<Unit>| {
        while let Some((_, us)) = ranged.next_if(|(at, _)| *at <= before) {
            units.extend(us);
        }
    };
    let last = sheet_units.len();
    for (at, (member, notes, fitting_sheet)) in sheet_units.into_iter().enumerate() {
        take_ranged(at, &mut units);
        let p = dir.join(&member.path);
        let hint = match fitting_sheet {
            // Declared section labels: one table, never split (see
            // `fit::region_read_hint`).
            SheetHint::Read(_) if target.sections().is_some() => None,
            SheetHint::Read(s) => Some(Some(s)),
            SheetHint::Ask => crate::fit::region_read_hint(&p, member.sheet.as_deref(), target, limits),
            SheetHint::NoSplit => None,
        };
        let region_sheet = hint.clone().flatten();
        let crate::fit::GatedRegions { regions, headed_unfit, header_like_data, adopted_over_data, used_start_row } = match hint {
            // The split proposes blocks; only those that pass the gates
            // against the target are members (the design's table is keyed
            // on exactly that). The rest are runs nothing reads.
            Some(sheet_hint) => crate::fit::gated_regions(&p, sheet_hint.as_deref(), target, limits),
            // A workbook with several sheets whose member is not tied to
            // one of them: nothing here can say which sheet is meant, so no
            // region discovery runs for it.
            None => Default::default(),
        };
        // Runs the split threw away: with a window applied, no member reads
        // those lines. Every member of this file says which they were, and
        // one shaped like the blocks that were kept waits on a person —
        // "the split was possible" is not "nothing was lost".
        let dropped: Vec<String> = regions.dropped.iter().map(dropped_note).collect();
        let shaped: Vec<crate::engine::DroppedRun> = regions.table_shaped().copied().collect();
        let shaped_reason = (!shaped.is_empty()).then(|| {
            format!(
                "{} — accept only if those lines are not part of this dataset",
                shaped.iter().map(dropped_note).collect::<Vec<_>>().join("; ")
            )
        });
        // A block that adopted the header run above it in place of a header
        // its own frame promoted asks a person whether that row is data: a
        // title line over a year-headed table is the same shape, and there
        // the row was the header.
        let over_data = |w: &RowWindow| -> Option<String> {
            adopted_over_data.iter().find(|(s, _)| *s == w.start).map(|(_, n)| n.clone())
        };
        let n = regions.windows.len();
        match n {
            0 => units.push(Unit {
                member,
                // A by-name target missing a block whose "header" reads like
                // data is not asked — that header is a data row — but the
                // block is still named, so the reading is not silent. The
                // cost: a year-headed block (`STATE;2008;…` over numbers)
                // reads as data by that test and gets only this note.
                notes: {
                    let mut ns = notes;
                    if target.names_a_column() {
                        ns.extend(header_like_data.iter().map(|w| {
                            format!(
                                "{LIKE_DATA_PREFIX}{}–{} whose header reads like data (a number over a \
                                 numeric column); this file is read whole",
                                w.start + 1,
                                w.end
                            )
                        }));
                    }
                    ns
                },
                window: None,
                // No block passed, so the file is read whole. If the split saw
                // a table with its own header there, reading past it is a
                // judgement — the same file read whole used to answer with
                // that header as a data row, and say nothing.
                // Only for a target that binds by name: a purely positional
                // one (`col_N`) cannot bind any header, so a headed block
                // failing it says nothing about the whole-file reading, and
                // the question would always be answered yes.
                review: if target.names_a_column() { whole_read_reason(&headed_unfit) } else { None },
                dropped: Vec::new(),
                shaped: Vec::new(),
                region_sheet: region_sheet.clone(),
                used_start_row,
                declared: None,
            }),
            1 => {
                let w = regions.windows[0];
                let mut notes = notes;
                notes.push(format!(
                    "one proper block in this file, split at blank rows (lines {}–{})",
                    w.start + 1,
                    w.end
                ));
                notes.extend(dropped);
                units.push(Unit {
                    member,
                    notes,
                    window: Some(w),
                    review: merge_reason(over_data(&w), shaped_reason),
                    dropped: regions.dropped.clone(),
                    shaped: shaped.clone(),
                    region_sheet: region_sheet.clone(),
                    used_start_row,
                    declared: None,
                });
            }
            _ => {
                for w in regions.windows {
                    let mut member = member.clone();
                    member.region = Some(w.ordinal);
                    let mut notes = notes.clone();
                    let split =
                        format!("table {} of {n} in this file, split at blank rows", w.ordinal);
                    let review = merge_reason(
                        merge_reason(
                            Some(format!(
                                "{split} — accept only if it is the same kind of table as the others"
                            )),
                            over_data(&w),
                        ),
                        shaped_reason.clone(),
                    );
                    notes.push(split);
                    notes.extend(dropped.iter().cloned());
                    units.push(Unit {
                        member,
                        notes,
                        window: Some(w),
                        review,
                        dropped: regions.dropped.clone(),
                        shaped: shaped.clone(),
                        region_sheet: region_sheet.clone(),
                        used_start_row,
                        declared: None,
                    });
                }
            }
        }
    }

    take_ranged(last, &mut units);

    // `exclude` also takes exact member references, applied after expansion.
    // An entry that removes nothing is a typo — the member it named is still
    // in the dataset and nothing said so — which is an error, not a no-op.
    for x in target.exclude.iter().filter(|x| x.contains('#')) {
        // The same entry in both passes: it removed a file by glob back in
        // `lockfile::resolve_excluded`, and it names a member here. Applying
        // both drops two different things at once — the file, and a table of
        // another file — and the pile fits, locks and exits 0 having lost
        // one. Neither reading is more right than the other, so the pile is
        // refused before anything is fitted, exactly as two members under
        // one name are.
        let file = excluded_files.iter().find(|(pat, _)| pat == x).map(|(_, rel)| rel);
        let named = units.iter().find(|u| *x == u.member.name());
        if let (Some(rel), Some(u)) = (file, named) {
            anyhow::bail!(
                "exclude {x:?} of `{}` names two things: the file `{rel}`, which it removed \
                 as a file name, and {}, which it removes as a member reference. A `#` in a \
                 file name collides with the way sheet and region members are named, and \
                 dropping both at once loses a table without saying so. The remedy is to \
                 rename the file whose own name contains `#`, or to narrow `files` so it is \
                 not a member.",
                target.name,
                describe_member(&u.member),
            );
        }
        let before = units.len();
        units.retain(|u| *x != u.member.name());
        // An entry that already removed a FILE in the glob pass has removed
        // something, even when — as here, `file` is `Some` and `named` is
        // `None` — it names no member: `odd#name.csv` is a plain file whose
        // own name happens to contain `#`, not a table nothing dropped.
        if units.len() == before && file.is_none() {
            anyhow::bail!(
                "exclude {x:?} removes no member of `{}`. Members are named relative to the \
                 target: {}",
                target.name,
                units.iter().take(6).map(|u| format!("{:?}", u.member.name())).collect::<Vec<_>>().join(", ")
            );
        }
    }

    // Two members with one name have one sidecar path, and whichever is
    // fitted second overwrites the other's spec. It is a fact about the
    // pile rather than about either member, so the pile is refused whole,
    // here — before anything is fitted, written, or locked.
    let mut names: Vec<(String, usize)> =
        units.iter().enumerate().map(|(i, u)| (u.member.name(), i)).collect();
    names.sort();
    if let Some(w) = names.windows(2).find(|w| w[0].0 == w[1].0) {
        let name = &w[0].0;
        anyhow::bail!(
            "two members of `{}` are both named {name:?}: {} and {}. A `#` in a file name \
             collides with the way sheet and region members are named, and one sidecar path \
             ({name}.tdy.toml) cannot be two specs. The remedy is to rename the file whose own \
             name contains `#`, or to narrow `files` so it is not a member; `exclude = \
             '{name}'` would remove both, since it names both.",
            target.name,
            describe_member(&units[w[0].1].member),
            describe_member(&units[w[1].1].member),
        );
    }
    Ok(units)
}

/// The member one declared range is. What lies around the range is asked
/// here, so a reused plan is asked it as a new one is.
fn range_unit(
    rel: &str,
    p: &Path,
    r: &crate::fit::DeclaredRange,
    all: &[crate::fit::DeclaredRange],
    limits: crate::config::Limits,
) -> Unit {
    let mut member = MemberRef::file(rel.to_string());
    if all.len() > 1 {
        member.region = Some(r.ordinal);
    }
    // A sheet that cannot be read is refused where the member is planned.
    let around = crate::fit::range_surroundings(p, r, all, limits).unwrap_or_default();
    Unit {
        member,
        notes: around.notes,
        window: None,
        review: around.review,
        dropped: Vec::new(),
        shaped: Vec::new(),
        region_sheet: Some(r.sheet.clone()),
        used_start_row: None,
        declared: Some(r.clone()),
    }
}

/// Does this note say what a declared range reads, or what lies around it?
fn is_range_note(n: &str) -> bool {
    use crate::fit::{RANGE_EDGE, RANGE_OUTSIDE, RANGE_READ};
    n.starts_with(RANGE_READ) || n.starts_with(RANGE_EDGE) || n.starts_with(RANGE_OUTSIDE)
}

/// The question a whole-file member is asked when the split found headed
/// tables in it that do not fit; `None` when it found none.
fn whole_read_reason(headed: &[RowWindow]) -> Option<String> {
    let at = |w: &RowWindow| format!("lines {}–{}", w.start + 1, w.end);
    match headed {
        [] => None,
        [w] => Some(format!(
            "the split found a table with its own header at {} that does not fit the declared \
             table; this file is read whole — accept only if that is intended",
            at(w)
        )),
        several => Some(format!(
            "the split found tables with their own headers at {} that do not fit the declared \
             table; this file is read whole — accept only if that is intended",
            several.iter().map(at).collect::<Vec<_>>().join(" and ")
        )),
    }
}

/// One member as a phrase, for a message that has to tell apart two members
/// that share a name.
fn describe_member(m: &MemberRef) -> String {
    match (&m.sheet, m.region) {
        (Some(s), Some(r)) => format!("block {r} of sheet {s:?} of `{}`", m.path),
        (Some(s), None) => format!("sheet {s:?} of `{}`", m.path),
        (None, Some(r)) => format!("block {r} of `{}`", m.path),
        (None, None) => format!("the file `{}`", m.path),
    }
}

/// How a discarded run reads in a note and in a review reason. The prefix
/// is fixed so `fit_pile` can strip a reused sidecar's copy of it — the
/// dropped runs are a fact about *this* fit's split — and so
/// `render_pile_text` can find it.
fn dropped_note(d: &crate::engine::DroppedRun) -> String {
    format!(
        "a run of {} line(s) at lines {}–{} was not read",
        d.end - d.start,
        d.start + 1,
        d.end
    )
}

/// The same run, for a member whose spec reads the file whole: those lines
/// are read after all, so the note that says nothing read them is false and
/// this one replaces it. Prefix fixed for the same two reasons
/// [`dropped_note`]'s is.
fn read_anyway_note(d: &crate::engine::DroppedRun) -> String {
    format!(
        "the split found a run of {} line(s) at lines {}–{} outside the proper block; \
         this spec reads the whole file",
        d.end - d.start,
        d.start + 1,
        d.end
    )
}

/// [`read_anyway_note`]'s own shape.
fn is_read_anyway_note(n: &str) -> bool {
    n.starts_with("the split found a run of ")
}

/// How the note for a block whose promoted header reads like data begins.
const LIKE_DATA_PREFIX: &str = "the split found a block at lines ";

/// How the note opens on a workbook read through the one sheet whose table
/// passes the gates only with a review ([`crate::fit::SheetDiscovery::reviewable`]).
const ONLY_SHEET: &str = "the only table that passes the gates is on sheet ";

/// And on a workbook with several of them, which is refused.
const SEVERAL_SHEETS: &str = "no sheet fits outright, and ";

/// Does this note name lines nothing read? [`dropped_note`]'s own shape.
fn is_dropped_note(n: &str) -> bool {
    n.starts_with("a run of ") && n.ends_with("was not read")
}

/// Did a sidecar get thrown away for this member — refused by the loader,
/// or tdy's own written for a block that has since been renumbered? The
/// prefixes are fixed so `render_pile_text` can find them.
fn is_refusal_note(n: &str) -> bool {
    n.starts_with("sidecar refused: ") || n.starts_with("sidecar window was ") || n.starts_with("the lock's plan ")
}

/// The notes the CLI shows under a member. Most of a spec's notes are
/// sidecar detail; these are the ones about lines nothing read and about an
/// edit that was discarded, which a person reading the pile has to see.
fn shown_notes(m: &MemberReport) -> impl Iterator<Item = &String> {
    m.notes
        .iter()
        .filter(|n| {
            is_dropped_note(n)
                || is_read_anyway_note(n)
                || is_refusal_note(n)
                || n.starts_with(LIKE_DATA_PREFIX)
                || n.starts_with(ONLY_SHEET)
                || is_range_note(n)
                || n.starts_with(SEVERAL_SHEETS)
                || n.starts_with(crate::fit::NOT_UNPIVOTED)
                || n.starts_with(crate::fit::NOTES_UNDER)
                || n.contains(crate::fit::SECTION_LABELS)
                || n.starts_with(crate::fit::ONE_CELL_ROWS_READ)
                || n.starts_with(crate::sniff::ENCODING_GUESSED)
                || crate::sniff::is_encoding_exception_note(n)
                || n.as_str() == crate::sniff::SUMMARY_ROW_DROPPED
                || crate::sniff::is_skipped_leading_note(n)
                || n.starts_with(crate::magnitude::UNCHECKED_PREFIX)
        })
}

/// Whether `spec` reads, in a column the target declares, a token as NULL
/// that is neither in the built-in vocabulary nor in that column's declared
/// `na_values`. A text column has no built-in vocabulary (`fit::type_one`
/// gives it none: "NA" is Namibia), so there every token must be declared —
/// counting the vocabulary for it left a retracted `na_values = 'NA'` on a
/// TEXT column nulling `NA` after the refit, under "fits (existing spec)".
fn undeclared_na(spec: &crate::spec::ParseSpec, target: &Target) -> bool {
    spec.columns.iter().any(|c| {
        let declared = target.columns.iter().find(|tc| tc.name == c.name).map(|tc| tc.na_values.as_slice());
        let text = c.dtype == crate::spec::DType::Utf8;
        c.parse.na_values.iter().any(|n| {
            (text || !crate::sniff::NA_TOKENS.iter().any(|t| t.eq_ignore_ascii_case(n)))
                && !declared.is_some_and(|d| d.iter().any(|t| t.eq_ignore_ascii_case(n)))
        })
    })
}

/// A multi-line message as one line — a sidecar's refusal can list several
/// validation problems, and a note is one line under the member.
fn one_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A window as a person counts lines: 1-based and inclusive, or "the whole
/// file" when there is none.
/// When a reused region sidecar reads a different block from the one the
/// split gives this member: `(what the sidecar reads, what the split
/// gives)`, each as "block N (lines a–b)" or "block N (A1:C4)". `None` when
/// they agree, and for a sidecar that reads the whole file or sheet (a
/// different question, answered by `Unit::whole_file_notes`). A sheet
/// block is compared by its A1 `range` and ordinal, computed by the same
/// function that framed it.
fn window_disagreement(
    spec: &ParseSpec,
    window: RowWindow,
    expected_range: impl FnOnce() -> Option<String>,
) -> Option<(String, String)> {
    let block = |o: u32, at: String| format!("block {o} ({at})");
    match &spec.extraction {
        Extraction::Delimited { region: Some(d), .. } if *d != window => Some((
            block(d.ordinal, lines_of(Some(*d))),
            block(window.ordinal, lines_of(Some(window))),
        )),
        Extraction::Excel { region_ordinal: Some(o), range, .. } => {
            let want = expected_range();
            (*o != window.ordinal || *range != want).then(|| {
                (
                    block(*o, range.clone().unwrap_or_else(|| "the whole sheet".into())),
                    block(window.ordinal, want.unwrap_or_else(|| "an unreadable range".into())),
                )
            })
        }
        _ => None,
    }
}

fn lines_of(w: Option<RowWindow>) -> String {
    match w {
        Some(w) => format!("lines {}–{}", w.start + 1, w.end),
        None => "the whole file".to_string(),
    }
}

/// What a sheet member's spec records about the expansion it came from.
fn expansion_note(d: &crate::fit::SheetDiscovery) -> String {
    format!(
        "of {} sheets, {} produce the declared table: {}{}",
        d.total,
        d.fitting.len(),
        d.fitting.join(", "),
        if d.rejected.is_empty() { String::new() } else { format!("; {} do not", d.rejected.join(", ")) }
    )
}

/// Rows read per member for the magnitude check: a median over this many
/// is settled long before the file ends, and the read is bounded.
const MAGNITUDE_ROWS: usize = 2000;

/// Append a second review reason to the first, the way the magnitude pass
/// merges its own reason into a member's `review`.
fn merge_reason(base: Option<String>, extra: Option<String>) -> Option<String> {
    match (base, extra) {
        (Some(b), Some(e)) => Some(format!("{b}; {e}")),
        (Some(b), None) => Some(b),
        (None, Some(e)) => Some(e),
        (None, None) => None,
    }
}

/// Fit every member the target's globs match; write sidecars and — if all of
/// them fit — the lock. Returns the full report either way: a failed pile is
/// an answer, not an absence of one.
pub async fn fit_pile(
    target_path: &Path,
    cfg: &Config,
    opts: FitOpts<'_>,
) -> Result<PileReport> {
    let limits = cfg.limits;
    let target = Target::load(target_path)?;
    let dir = lockfile::target_dir(target_path);
    // How the directory disagrees with the lock as it stands *now*, before
    // this fit touches it: what a dry run is asked about, and what a failed
    // fit leaves in place.
    if opts.prune_sidecars && target.plans != PlanStore::Lock {
        anyhow::bail!(
            "--prune-sidecars moves sidecars into the lock, and `{}` keeps its plans in \
             sidecars. Declare plans = 'lock' in its WITH clause first.",
            target.name
        );
    }
    // Read once: the drift below and the carry-over further down both need
    // it, and a lock holding thousands of members is not free to parse.
    let loaded = lockfile::Lock::load(target_path);
    let drift = match &loaded {
        Ok(Some(lock)) => lockfile::drift(lock, &target, target_path)
            .map(|d| d.iter().map(|x| x.message()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let (rels, excluded_files) = lockfile::resolve_excluded(&target, target_path)?;

    if rels.is_empty() {
        anyhow::bail!(
            "no files matched {:?} beside {}",
            target.files,
            target_path.display()
        );
    }

    // Confined mode: every member must resolve under the root before anything
    // is read or written. Checked for the whole pile up front — a fit that
    // sniffed three members and then refused the fourth would already have
    // written three sidecars on the strength of a declaration that reaches
    // outside the served tree.
    if let Some(root) = opts.root {
        for rel in &rels {
            crate::fileio::confine(&dir.join(rel), root).with_context(|| {
                format!(
                    "`{}` resolves member {rel} outside the served root; \
                     a target under --root may only reach files under --root",
                    target.name
                )
            })?;
        }
    }

    // A previous lock's acceptances carry over for entries that have not
    // changed — drift is what expires them, so re-fitting an untouched
    // dataset must not ask the same question twice.
    let previous = loaded?;
    use crate::member::MemberRef;

    let units = expand_units(&rels, &target, &dir, limits, &excluded_files)?;
    if units.is_empty() {
        anyhow::bail!(
            "every member of `{}` is excluded by its own declaration, so there is no dataset \
             to lock. Drop an `exclude` entry, or widen `files`.",
            target.name
        );
    }

    // `--accept` names members the way the report does. A member is
    // identified by its path *relative to the target* (plus an optional
    // sheet), so that is what --accept must name. Matching on the basename
    // accepted the wrong file when two directories held the same name, and
    // could never accept a member in a subdirectory at all. An absolute
    // argument is made relative to the target exactly as the lock's member
    // paths are (`member::relative_to_target`, `lockfile::resolve`), so
    // both sides are named one way.
    let accepted_now: Vec<MemberRef> = opts
        .accept
        .iter()
        .map(|a| {
            let text = crate::member::relative_to_target(&a.to_string_lossy(), &dir);
            match MemberRef::resolve(&text, |m| units.iter().any(|u| &u.member == m)) {
                Ok(Some(m)) => Ok(m),
                Ok(None) => Err(anyhow::anyhow!(
                    "--accept {text:?} is not a member of `{}`. Members are named relative to the \
                     target: {}",
                    target.name,
                    units.iter().take(6).map(|u| format!("{:?}", u.member.name())).collect::<Vec<_>>().join(", ")
                )),
                Err(several) => Err(anyhow::anyhow!(
                    "--accept {text:?} could mean {} — name the file and the sheet unambiguously",
                    MemberRef::names(&several)
                )),
            }
        })
        .collect::<Result<_>>()?;

    let mut reports: Vec<MemberReport> = Vec::new();
    let mut lock_members: Vec<Member> = Vec::new();
    // Every fitted member, for the pile-level magnitude check once all of
    // them are known.
    let mut fitted_specs: Vec<FittedMember> = Vec::new();
    let mut failed = 0usize;
    let mut needs_review = 0usize;

    // Where each member's plan is read from (`plans::Plans::plan_for`: its
    // sidecar when the file exists, else the plan the previous lock holds
    // for it), and the facts that are properties of a plan rather than of
    // a member — conformance, the spec's own review reasons — computed once
    // per distinct lock-held plan instead of once per member.
    let plans = crate::plans::Plans::new(target_path, previous.as_ref());
    let lock_mode = target.plans == PlanStore::Lock;
    let mut conforms_by_id: HashMap<String, bool> = HashMap::new();
    let mut stale_na_by_id: HashMap<String, bool> = HashMap::new();
    let mut reasons_by_id: HashMap<String, Vec<String>> = HashMap::new();
    let mut held: Vec<HeldMember> = Vec::new();
    let mut to_prune: Vec<PathBuf> = Vec::new();
    let mut pruned = Pruned::default();
    let mut sidecars_written: Vec<usize> = Vec::new();
    let mut interner = Interner::default();

    let total = units.len();
    for (index, u) in units.iter().enumerate() {
        // The several-sheets note belongs to a refusal alone: a member
        // that fits (a hand-written sidecar settled it) reads a sheet.
        let several = u.notes.iter().find(|n| n.starts_with(SEVERAL_SHEETS)).cloned();
        let kept_notes: Vec<String> =
            u.notes.iter().filter(|n| !n.starts_with(SEVERAL_SHEETS)).cloned().collect();
        let (unit, unit_notes, window) = (&u.member, &kept_notes, &u.window);
        let rel = &unit.path;
        let sheet = unit.sheet.as_deref();
        let region = unit.region;
        let name = unit.name();
        let p = dir.join(rel);
        let (rows, rows_sheet) = unit_rows(u);
        let range = u.declared.as_ref().map(|r| r.a1.clone());
        let previous_entry = plans.entry(unit);
        crate::progress::emit(
            opts.progress.as_ref(),
            crate::progress::Event::MemberStarted {
                path: name.clone(),
                index,
                total,
            },
        );
        // One labelled block per member, so every path out of the work below
        // lands in the same place and `MemberFinished` is emitted exactly
        // once — a UI that missed an event would leave a spinner running
        // forever on a file that had in fact finished.
        'member: {
        // A fresh plan that still conforms IS the plan, whoever wrote it and
        // wherever it is kept. A hand-written one is a human assertion the
        // planner must never overwrite (a contradiction is an error, not a
        // replan); a tool-written one is reused because the acceptance
        // machinery is about *that recorded plan* — replanning on every run
        // would let a nondeterministic model quietly swap the frame out from
        // under a review, and it would re-spend money answering a settled
        // question. Either way it is re-proved: conformance and a dry run,
        // every time.
        let sidecar_file = crate::sidecar::sidecar_path_for(&p, sheet, region).exists();
        let loaded = plans.plan_for(&p, unit);
        // A plan the loader refuses is a person's edit (or a lock's) being
        // discarded. Re-planning is the right thing to do — the split's own
        // window is the one fact a sidecar cannot be trusted about — but
        // doing it in silence leaves the member reading exactly as it did
        // before, with nothing to say why the edit had no effect.
        let mut refused: Option<String> = loaded.as_ref().err().map(|e| {
            let m = one_line(&format!("{e:#}"));
            let whose = if sidecar_file { "sidecar" } else { "the lock's plan" };
            format!("{whose} refused: {}; re-planned", m.trim_end_matches('.'))
        });
        let loaded = loaded.ok().flatten();
        // A lock-held plan is about the bytes the lock recorded; the hash is
        // taken once here and is the member's fingerprint below.
        let mut fingerprint: Option<(String, u64)> = None;
        let mut fresh = None;
        if let Some(plan) = &loaded {
            if plan.edited() {
                refused = Some(format!(
                    "the lock's plan for this member no longer hashes to its id (the lock was \
                     edited by hand){}; re-planned",
                    previous.as_ref().map(crate::plans::written_by_note).unwrap_or_default()
                ));
            } else if let crate::plans::State::AsLocked { blake3, bytes } = &plan.state {
                let fp = crate::sidecar::hash_file(&p)?;
                if fp.0 == *blake3 && fp.1 == *bytes {
                    fresh = loaded.clone();
                }
                fingerprint = Some(fp);
            } else if plan.state == crate::plans::State::Fresh {
                fresh = loaded.clone();
            }
        }
        // `--prune-sidecars`: a tool-written sidecar is compared with the
        // plan this fit proves for the member; only an identical one moves
        // into the lock. A person's sidecar is never touched.
        let mut pre_planned: Option<Result<crate::fit::Planned, FitError>> = None;
        let mut prune_this: Option<PathBuf> = None;
        if opts.prune_sidecars && sidecar_file {
            match &loaded {
                Some(plan) if plan.method == InferenceMethod::Manual => pruned.kept_manual += 1,
                _ => {
                    let planned = plan_member(u, &p, &target, cfg, opts.progress.as_ref()).await;
                    let same = match (&planned, &loaded) {
                        (Ok(pl), Some(plan)) => {
                            crate::plans::spec_id(&pl.fitted.spec, pl.method, pl.model.as_deref()).ok()
                                == crate::plans::spec_id(&plan.spec, plan.method, plan.model.as_deref()).ok()
                        }
                        _ => false,
                    };
                    if same {
                        pruned.moved += 1;
                        prune_this = Some(crate::sidecar::sidecar_path_for(&p, sheet, region));
                        fresh = None;
                    } else {
                        pruned.kept_differs += 1;
                    }
                    pre_planned = Some(planned);
                }
            }
        }
        // A tool-written unpivot under a declared wide reading is the
        // declaration's own consequence over this file's header, and only a
        // plan sees the header: `keys` gaining an entry the file has leaves a
        // conforming sidecar that reads one column too few. Re-planned every
        // fit; a person's sidecar is theirs and is held to conformance.
        if target.wide().is_some()
            && fresh.as_ref().is_some_and(|plan| {
                plan.method == InferenceMethod::Heuristic
                    && plan.spec.transforms.iter().any(|t| matches!(t, crate::spec::Transform::Unpivot { .. }))
            })
        {
            fresh = None;
        }
        // The sniffer promotes one row of header and never more: a
        // tool-written plan that promotes several was made under a declared
        // `header_rows` since retracted. (A changed one is caught by
        // conformance.)
        if target.header_rows.is_none()
            && fresh.as_ref().is_some_and(|plan| {
                plan.method == InferenceMethod::Heuristic
                    && plan.spec.transforms.iter().any(
                        |t| matches!(t, crate::spec::Transform::PromoteHeader { rows, .. } if *rows > 1),
                    )
            })
        {
            fresh = None;
        }
        // A tool-written plan that reads a token as NULL which neither the
        // built-in vocabulary nor the target's `na_values` names was planned
        // under a declaration since retracted. It still conforms — a spec may
        // null more than the target lists, as a person's sidecar does — so
        // only a new plan stops reading `.....` as NULL once nobody says so.
        if fresh.as_ref().is_some_and(|plan| {
            plan.method == InferenceMethod::Heuristic && {
                let stale = || undeclared_na(&plan.spec, &target);
                match plan.lock_id() {
                    Some(id) => *stale_na_by_id.entry(id.to_string()).or_insert_with(stale),
                    None => stale(),
                }
            }
        }) {
            fresh = None;
        }
        // A tool-written plan that leaves a text file's encoding unset was
        // written when a file that is not valid UTF-8 was guessed afresh at
        // every execution and nothing said so. A new plan records the guess
        // and names it; one pass over the member finds the case.
        if fresh.as_ref().is_some_and(|plan| {
            plan.method == InferenceMethod::Heuristic
                && matches!(
                    &plan.spec.extraction,
                    crate::spec::Extraction::Delimited { encoding: None, .. }
                        | crate::spec::Extraction::FixedWidth { encoding: None, .. }
                        | crate::spec::Extraction::Lines { encoding: None, .. }
                )
                && matches!(crate::stream::valid_utf8(&p, cfg.limits), Ok(false))
        }) {
            fresh = None;
        }
        // A plan made under a declared `encoding` says so in a note, and one
        // made under another declaration, or none, was not checked against
        // this one: a retracted declaration leaves a conforming plan that
        // still reads the text as nobody now says, and a new one has never
        // had the member's bytes held against it. A person's sidecar is
        // theirs and is held to conformance.
        if fresh.as_ref().is_some_and(|plan| {
            plan.method != InferenceMethod::Manual
                && matches!(
                    &plan.spec.extraction,
                    crate::spec::Extraction::Delimited { .. }
                        | crate::spec::Extraction::FixedWidth { .. }
                        | crate::spec::Extraction::Lines { .. }
                )
                && plan.notes().iter().find_map(|n| crate::sniff::declared_label(n).map(str::to_string))
                    != target.encoding
        }) {
            fresh = None;
        }
        // Likewise a declared `format`: a plan of a member that is not a
        // workbook names the declaration it was made under, and one made
        // under another, or none, is planned again.
        if fresh.as_ref().is_some_and(|plan| {
            plan.method != InferenceMethod::Manual
                && !matches!(&plan.spec.extraction, crate::spec::Extraction::Excel { .. })
                && plan.notes().iter().find_map(|n| n.strip_prefix(crate::sniff::FORMAT_DECLARED).map(str::to_string))
                    != target.format.map(|f| f.label().to_string())
        }) {
            fresh = None;
        }
        // A column's declared layouts replace the ones tried unasked, so a
        // tool-written plan reading a date with a layout that is neither
        // declared nor one of those was made under a declaration since
        // retracted. (A changed one is caught by conformance.)
        if fresh.as_ref().is_some_and(|plan| {
            plan.method != InferenceMethod::Manual && crate::fit::undeclared_format(&plan.spec, &target)
        }) {
            fresh = None;
        }
        // Likewise a column read from the member's name: tdy writes that only
        // under a declaration, so its own plan holding one the target no
        // longer declares is planned again.
        if fresh.as_ref().is_some_and(|plan| {
            plan.method != InferenceMethod::Manual && crate::fit::undeclared_source(&plan.spec, &target)
        }) {
            fresh = None;
        }
        // And a declared range: a plan of tdy's own that read one, under a
        // target that declares none, is planned again. (A changed one is
        // caught by conformance.)
        if target.ranges.is_empty()
            && fresh.as_ref().is_some_and(|plan| {
                plan.method != InferenceMethod::Manual
                    && plan.notes().iter().any(|n| n.starts_with(crate::fit::RANGE_READ))
            })
        {
            fresh = None;
        }
        // And section labels, in both directions: a step the target no
        // longer declares, and a plan with no step under a target that does.
        if fresh.as_ref().is_some_and(|plan| {
            plan.method != InferenceMethod::Manual && crate::fit::sections_replan(&plan.spec, &target)
        }) {
            fresh = None;
        }
        if let Some(plan) = fresh {
            let manual = plan.method == InferenceMethod::Manual;
            let conforming = match plan.lock_id() {
                Some(id) => *conforms_by_id
                    .entry(id.to_string())
                    .or_insert_with(|| crate::conform::conforms(&plan.spec, &target).is_ok()),
                None => crate::conform::conforms(&plan.spec, &target).is_ok(),
            };
            // The sidecar names an ordinal (`load_member` proved that); only
            // the split knows which rows that block actually is. Blocks are
            // numbered among those that pass the gates, so a declaration
            // that lets one more through renumbers the rest and the sidecar
            // written for `#1` now reads `#2`'s rows: reused, one block is
            // read twice and another lost. Costs no I/O for text (the true
            // window is in hand) and one workbook open for a sheet block.
            let disagreement = window.and_then(|w| {
                window_disagreement(&plan.spec, w, || {
                    crate::fit::region_a1(&p, u.region_sheet.as_deref()?, w, limits).ok()
                })
            });
            // tdy's own plan is re-planned, saying so; a person's
            // (`manual`) is a contradiction they have to settle.
            if let (Some((was, now)), false) = (&disagreement, manual) {
                refused = Some(format!("sidecar window was {was}, the split now gives {now}; re-planned"));
            } else if manual || conforming {
                let spec = plan.spec.clone();
                let mut notes = plan.notes();
                // The expansion note is a fact about *this* fit's discovery,
                // not about the fit the plan was written in: a reused member
                // of a workbook that has since gained or lost a fitting sheet
                // would otherwise report a different sheet count from its
                // own siblings.
                notes.retain(|n| !(n.starts_with("of ") && n.contains(" sheets, ")));
                notes.retain(|n| !(n.starts_with("table ") && n.ends_with("split at blank rows")));
                notes.retain(|n| !n.starts_with("one proper block in this file"));
                notes.retain(|n| !is_dropped_note(n));
                notes.retain(|n| !n.starts_with(LIKE_DATA_PREFIX));
                notes.retain(|n| !is_read_anyway_note(n));
                notes.retain(|n| !is_range_note(n));
                // The split's notes and its review reason are true of a spec
                // that reads one block. A plain member may legitimately reuse
                // a hand-written whole-file spec instead — and then those
                // lines *are* read, so the same facts have to be said the
                // other way round and the person asked the other question.
                // The gate does not move: a whole-file read over a run shaped
                // like the block is still a judgement.
                let whole_file = u.window.is_some()
                    && match &spec.extraction {
                        Extraction::Delimited { region, .. } => region.is_none(),
                        Extraction::Excel { region_ordinal, .. } => region_ordinal.is_none(),
                        _ => true,
                    };
                let (unit_notes, unit_review) = if whole_file {
                    (u.whole_file_notes(), u.whole_file_reason())
                } else {
                    (unit_notes.clone(), u.review.clone())
                };
                notes.extend(unit_notes);
                let via = match plan.method {
                    InferenceMethod::Manual => "manual",
                    InferenceMethod::Llm => "llm",
                    InferenceMethod::Heuristic => "existing",
                };
                // A hand-edited window that still names its own ordinal
                // passes every check a sidecar can make on itself, and
                // reusing it makes two members read one block and total a
                // plausible wrong number.
                if let Some((was, now)) = &disagreement {
                    failed += 1;
                    reports.push(MemberReport {
                        path: rel.clone(),
                        sheet: unit.sheet.clone(),
                        region,
                        window: spec_window(&spec),
                        rows,
                        rows_sheet: rows_sheet.clone(),
                        range: range.clone(),
                        status: MemberStatus::Contradicts,
                        via: Some(via.into()),
                        sources: Vec::new(),
                        review: None,
                        accepted: false,
                        notes: Vec::new(),
                        problems: vec![Problem {
                            kind: "contradicts".into(),
                            column: None,
                            message: format!(
                                "the sidecar reads {was}, but in the blank-row split this \
                                 member is {now}. A region member's spec must read its \
                                 own block: correct the window, or delete the sidecar and \
                                 re-run `tdy fit`."
                            ),
                            want: None,
                            tried: Vec::new(),
                            header: Vec::new(),
                            choices: Vec::new(),
                            field: None,
                            long_form: None,
                        }],
                        proposals: Vec::new(),
                        in_lock: false,
                    });
                    break 'member;
                }
                if !conforming {
                    let m = crate::conform::conforms(&spec, &target).err().unwrap_or_default();
                    failed += 1;
                    reports.push(MemberReport {
                        path: rel.clone(),
                        sheet: unit.sheet.clone(),
                        region,
                        window: spec_window(&spec),
                        rows,
                        rows_sheet: rows_sheet.clone(),
                        range: range.clone(),
                        status: MemberStatus::Contradicts,
                        via: Some(via.into()),
                        sources: Vec::new(),
                        review: None,
                        accepted: false,
                        notes: Vec::new(),
                        problems: m
                            .iter()
                            .map(|x| Problem {
                                kind: "contradicts".into(),
                                column: None,
                                message: x.message(),
                                want: None,
                                tried: Vec::new(),
                                header: Vec::new(),
                                choices: Vec::new(),
                                field: None,
                                long_form: None,
                            })
                            .collect(),
                        proposals: Vec::new(),
                        in_lock: false,
                    });
                    break 'member;
                }
                // The dry run (`engine::dry_run` is this preview of 200
                // rows). When it read the whole member, its batch is what
                // the magnitude pass below would read again: kept as the
                // member's profile instead — for a pile of one-record
                // documents, that pass was a second dry run of every member.
                let dry = crate::engine::preview_whole(&spec, &p, limits, 200);
                let profile = match &dry {
                    Ok((batch, true)) => Some(magnitude_profile(&spec, batch)),
                    _ => None,
                };
                if let Err(e) = dry {
                    failed += 1;
                    reports.push(MemberReport {
                        path: rel.clone(),
                        sheet: unit.sheet.clone(),
                        region,
                        window: spec_window(&spec),
                        rows,
                        rows_sheet: rows_sheet.clone(),
                        range: range.clone(),
                        status: MemberStatus::Error,
                        via: Some(via.into()),
                        sources: Vec::new(),
                        review: None,
                        accepted: false,
                        notes: Vec::new(),
                        problems: vec![Problem {
                            kind: "error".into(),
                            column: None,
                            message: format!("{e:#}"),
                            want: None,
                            tried: Vec::new(),
                            header: Vec::new(),
                            choices: Vec::new(),
                            field: None,
                            long_form: None,
                        }],
                        proposals: Vec::new(),
                        in_lock: false,
                    });
                    break 'member;
                }
                let review = {
                    let manual = plan.method == InferenceMethod::Manual;
                    let mut rs = match plan.lock_id() {
                        Some(id) => reasons_by_id
                            .entry(id.to_string())
                            .or_insert_with(|| crate::fit::review_reasons_of(&spec, &target, manual))
                            .clone(),
                        None => crate::fit::review_reasons_of(&spec, &target, manual),
                    };
                    // A model-framed plan's judgement is recorded in its
                    // provenance, not in the spec: reconstruct it, or the
                    // review gate would evaporate on the second `tdy fit`.
                    if plan.method == InferenceMethod::Llm {
                        rs.push(crate::fit::llm_frame_reason(
                            &spec,
                            plan.model.as_deref().unwrap_or("a model"),
                        ));
                    }
                    // A record read beside an empty array is a judgement the
                    // file, not the spec, records — unless a person wrote it.
                    if plan.method != InferenceMethod::Manual {
                        rs.extend(crate::fit::empty_array_reason(&spec, &p, limits));
                    }
                    (!rs.is_empty()).then(|| rs.join("; "))
                };
                let review = merge_reason(review, unit_review);
                let (blake3, bytes) = match fingerprint.take() {
                    Some(fp) => fp,
                    None => crate::sidecar::hash_file(&p)?,
                };
                // Where the plan is kept from now on. A lock-held plan stays
                // in the lock under `plans = 'lock'`; under `plans =
                // 'sidecars'` (the declaration was switched back) it is
                // written out as the member's sidecar, so nothing is lost.
                let keep_in_lock = plan.in_lock() && lock_mode;
                let mut digest = plan.digest.clone();
                if plan.in_lock() && !lock_mode && !opts.dry_run {
                    let mut full = (*spec).clone();
                    full.notes = plan.notes();
                    crate::sidecar::save_member(&p, sheet, region, &full, provenance_of(plan.method, plan.model.clone()))?;
                    digest = crate::plans::sidecar_digest(&p, sheet, region);
                }
                let identity =
                    identity_for(previous_entry, plan.lock_id(), &spec, plan.method, plan.model.as_deref())?;
                let is_accepted =
                    carry(previous_entry, &blake3, &review, identity.as_deref()) || accepted_now.contains(unit);
                let status = match (&review, is_accepted) {
                    (Some(_), false) => {
                        needs_review += 1;
                        MemberStatus::NeedsReview
                    }
                    _ => MemberStatus::Fits,
                };
                reports.push(MemberReport {
                    path: rel.clone(),
                    sheet: unit.sheet.clone(),
                    region,
                    window: spec_window(&spec),
                    rows,
                    rows_sheet: rows_sheet.clone(),
                    range: range.clone(),
                    status,
                    via: Some(via.into()),
                    sources: bindings(&spec),
                    review: review.clone(),
                    accepted: is_accepted,
                    notes: notes.clone(),
                    problems: Vec::new(),
                    proposals: Vec::new(),
                    in_lock: keep_in_lock,
                });
                fitted_specs.push(FittedMember {
                    report: reports.len() - 1,
                    spec: spec.clone(),
                    path: p.clone(),
                    blake3: blake3.clone(),
                    identity: identity.clone(),
                    profile,
                });
                lock_members.push(Member {
                    path: rel.clone(),
                    sheet: unit.sheet.clone(),
                    region,
                    blake3,
                    bytes,
                    spec_digest: if keep_in_lock { String::new() } else { digest },
                    review,
                    accepted: is_accepted,
                    spec: None,
                    notes: Vec::new(),
                    plan_check: None,
                });
                if keep_in_lock {
                    held.push(HeldMember {
                        member: lock_members.len() - 1,
                        id: plan.lock_id().unwrap_or_default().to_string(),
                        spec,
                        method: plan.method,
                        model: plan.model.clone(),
                        notes,
                    });
                }
                break 'member;
            }
        }
        let planned = match pre_planned.take() {
            Some(planned) => planned,
            None => plan_member(u, &p, &target, cfg, opts.progress.as_ref()).await,
        };
        match planned {
            Ok(planned) => {
                let (mut fitted, method, model) = (planned.fitted, planned.method, planned.model);
                fitted.spec.notes.extend(unit_notes.iter().cloned());
                fitted.review = merge_reason(fitted.review, u.review.clone());
                // Under `plans = 'lock'` a member with no sidecar file gets
                // none: its plan is recorded once in the lock. A member that
                // has one keeps it (a refused, stale or contradicted
                // tool-written sidecar is rewritten in place, as ever) —
                // nothing is deleted without `--prune-sidecars`.
                let in_lock = lock_mode && (!sidecar_file || prune_this.is_some());
                if !opts.dry_run && !in_lock {
                    crate::sidecar::save_member(&p, sheet, region, &fitted.spec, provenance_of(method, model.clone()))?;
                    sidecars_written.push(fitted_specs.len());
                }
                let (blake3, bytes) = match fingerprint.take() {
                    Some(fp) => fp,
                    None => crate::sidecar::hash_file(&p)?,
                };
                // The plan, without its notes (they are this member's), and
                // for a lock-held plan its id and the one copy every member
                // with that plan shares.
                let report_notes = fitted.spec.notes.clone();
                let notes = std::mem::take(&mut fitted.spec.notes);
                let (id, spec) = if in_lock {
                    let (id, spec) = interner.intern(fitted.spec, method, model.as_deref())?;
                    (Some(id), spec)
                } else {
                    (None, std::sync::Arc::new(fitted.spec))
                };
                let digest = match &id {
                    Some(id) => id.clone(),
                    None => crate::plans::sidecar_digest(&p, sheet, region),
                };
                let identity = identity_for(previous_entry, id.as_deref(), &spec, method, model.as_deref())?;
                let is_accepted = carry(previous_entry, &blake3, &fitted.review, identity.as_deref())
                    || accepted_now.contains(unit);
                let status = match (&fitted.review, is_accepted) {
                    (Some(_), false) => {
                        needs_review += 1;
                        MemberStatus::NeedsReview
                    }
                    _ => MemberStatus::Fits,
                };
                reports.push(MemberReport {
                    path: rel.clone(),
                    sheet: unit.sheet.clone(),
                    region,
                    window: spec_window(&spec),
                    rows,
                    rows_sheet: rows_sheet.clone(),
                    range: range.clone(),
                    status,
                    via: Some(
                        match method {
                            InferenceMethod::Llm => "llm",
                            _ => "heuristic",
                        }
                        .into(),
                    ),
                    sources: bindings(&spec),
                    review: fitted.review.clone(),
                    accepted: is_accepted,
                    notes: {
                        // On the report, not in the spec: the refusal is a
                        // fact about *this* fit, and the plan just recorded
                        // is the one that replaced the refused one.
                        let mut ns = report_notes;
                        ns.extend(refused.clone());
                        ns
                    },
                    problems: Vec::new(),
                    proposals: Vec::new(),
                    in_lock,
                });
                fitted_specs.push(FittedMember {
                    report: reports.len() - 1,
                    spec: spec.clone(),
                    path: p.clone(),
                    blake3: blake3.clone(),
                    identity: identity.clone(),
                    profile: None,
                });
                lock_members.push(Member {
                    path: rel.clone(),
                    sheet: unit.sheet.clone(),
                    region,
                    blake3,
                    bytes,
                    spec_digest: if in_lock { String::new() } else { digest },
                    review: fitted.review.clone(),
                    accepted: is_accepted,
                    spec: None,
                    notes: Vec::new(),
                    plan_check: None,
                });
                if let Some(id) = id {
                    held.push(HeldMember {
                        member: lock_members.len() - 1,
                        id,
                        spec,
                        method,
                        model,
                        notes,
                    });
                    if let Some(sc) = prune_this.take() {
                        to_prune.push(sc);
                    }
                }
            }
            Err(e) => {
                failed += 1;
                let status = match &e {
                    FitError::Gaps(_) => MemberStatus::Gaps,
                    _ => MemberStatus::Error,
                };
                let proposals = if opts.propose && status == MemberStatus::Gaps {
                    proposals_for(&p, u.declared.as_ref(), &target, limits)
                } else {
                    Vec::new()
                };
                reports.push(MemberReport {
                    path: rel.clone(),
                    sheet: unit.sheet.clone(),
                    region,
                    window: None,
                    rows,
                    rows_sheet: rows_sheet.clone(),
                    range: range.clone(),
                    status,
                    via: None,
                    sources: Vec::new(),
                    review: None,
                    accepted: false,
                    // What discovery found beside the refusal: tables on
                    // several sheets, none of which was read.
                    notes: refused
                        .into_iter()
                        .chain(several)
                        .collect(),
                    problems: problems_of_error(&e),
                    proposals,
                    in_lock: false,
                });
            }
        }
        }
        crate::progress::emit(
            opts.progress.as_ref(),
            crate::progress::Event::MemberFinished {
                path: name.clone(),
                index,
                total,
                status: reports.last().map(|r| r.status).unwrap_or(MemberStatus::Error),
            },
        );
    }

    // The pile-level question no single file can answer: is one member's
    // money in a different unit? Every fitted member's typical value per
    // numeric column, against the pile's; an outlier gets a review reason
    // and waits, like a shift does, and the acceptance carries over on the
    // same terms — the reason is deterministic, so an unchanged pile asks
    // once. Where the check cannot judge (too few values in a member, too
    // few members), the member says so: nothing waits, but a month in
    // cents among four-row files does not join unremarked. A lone file has
    // no pile to be out of scale with and is not named.
    if fitted_specs.len() >= 2 {
        let mut profiles: Vec<crate::magnitude::Profile> = Vec::with_capacity(fitted_specs.len());
        for f in &fitted_specs {
            profiles.push(match &f.profile {
                Some(m) => m.clone(),
                None => match crate::engine::preview(&f.spec, &f.path, limits, MAGNITUDE_ROWS) {
                    Ok(batch) => magnitude_profile(&f.spec, &batch),
                    Err(_) => crate::magnitude::Profile::default(),
                },
            });
        }
        for u in crate::magnitude::unchecked(&profiles) {
            reports[fitted_specs[u.member].report].notes.push(u.note());
        }
        let medians: Vec<crate::magnitude::Medians> = profiles.into_iter().map(|p| p.medians).collect();
        for o in crate::magnitude::outliers(&medians, crate::magnitude::THRESHOLD) {
            let f = &fitted_specs[o.member];
            let report = &mut reports[f.report];
            let unit = MemberRef { path: report.path.clone(), sheet: report.sheet.clone(), region: report.region };
            let review = match &report.review {
                Some(r) => Some(format!("{r}; {}", o.reason())),
                None => Some(o.reason()),
            };
            let is_accepted = carry(plans.entry(&unit), &f.blake3, &review, f.identity.as_deref()) || accepted_now.contains(&unit);
            let lock_member = lock_members
                .iter_mut()
                .find(|m| m.path == unit.path && m.sheet == unit.sheet && m.region == unit.region)
                .expect("a fitted member has a lock entry");
            lock_member.review = review.clone();
            lock_member.accepted = is_accepted;
            report.review = review;
            report.accepted = is_accepted;
            report.status = if is_accepted { MemberStatus::Fits } else { MemberStatus::NeedsReview };
        }
        needs_review = reports.iter().filter(|r| r.status == MemberStatus::NeedsReview).count();
    }

    // Lock-held plans, each recorded once. The id covers the provenance,
    // so a plan a model framed and the identical one the sniffer found are
    // two entries — neither misstates where it came from, and the review a
    // model's frame needs keeps riding on it.
    let specs = hold_plans(&mut lock_members, held);
    let lock_plans = lock_mode.then(|| LockPlans {
        members: lock_members.iter().filter(|m| m.spec.is_some()).count(),
        specs: specs.len(),
    });

    let fitted = lock_members.len();
    let mut lock_written = None;
    if failed == 0 && !opts.dry_run {
        // No partial lock. A dataset missing a month is the failure this
        // whole design refuses, and writing one here would make it the
        // default outcome of a bad afternoon.
        let lock = Lock {
            lock_version: Lock::version_for(&specs),
            target: target.name.clone(),
            target_hash: lockfile::target_hash(&target),
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            created_at: crate::sidecar::now_rfc3339(),
            specs,
            members: lock_members,
        };
        let p = lock.save(target_path)?;
        lock_written = Some(p.display().to_string());
        // Only now: the lock records every pruned plan, so deleting the
        // sidecar it came from loses nothing.
        for sc in &to_prune {
            std::fs::remove_file(sc).with_context(|| format!("cannot remove {}", sc.display()))?;
        }
    }

    // `plans = 'sidecars'` that just wrote a pile of identical sidecars:
    // say once that the option exists. Through the progress channel, never
    // into the pile text a script reads.
    if !lock_mode && !opts.dry_run && sidecars_written.len() >= PLANS_HINT_AT {
        if let Some(n) = largest_shared_plan(&fitted_specs, &sidecars_written) {
            crate::progress::emit(
                opts.progress.as_ref(),
                crate::progress::Event::Note(format!(
                    "note: {n} of the sidecars this fit wrote hold one plan. Declaring \
                     plans = 'lock' in the target's WITH clause keeps it once, in the lock."
                )),
            );
        }
    }

    Ok(PileReport {
        target: target.name.clone(),
        target_file: target_path.display().to_string(),
        declared_columns: target.columns.len(),
        members: reports,
        fitted,
        failed,
        needs_review,
        columns: target
            .columns
            .iter()
            .map(|c| TargetColumnReport {
                name: c.name.clone(),
                dtype: crate::fit::render(&c.dtype),
                nullable: c.nullable,
                matches: c.matches.clone(),
                if_missing_null: c.if_missing_null,
            })
            .collect(),
        // A fresh lock supersedes whatever the old one disagreed with.
        drift: if lock_written.is_some() { Vec::new() } else { drift },
        lock_written,
        dry_run: opts.dry_run,
        lock_plans,
        pruned: opts.prune_sidecars.then_some(pruned),
    })
}

/// How many sidecars of one plan a `plans = 'sidecars'` fit writes before
/// it says the option exists; `tdy draft` uses the same number of files.
pub const PLANS_HINT_AT: usize = 200;

/// A fitted member, for the passes that follow the member loop.
struct FittedMember {
    report: usize,
    spec: std::sync::Arc<ParseSpec>,
    path: PathBuf,
    blake3: String,
    /// The identity of its plan, when the previous lock held it ([`carry`]).
    identity: Option<String>,
    /// Its typical values, when its dry run already read all of it.
    profile: Option<crate::magnitude::Profile>,
}

/// One copy and one identity per distinct plan a fit records in the lock.
///
/// The identity is `plans::spec_id` — the sidecar serialiser's bytes, and
/// computing it costs what serialising a sidecar costs. A plan already seen
/// is recognised by a far cheaper serialisation of the same value: equal
/// JSON is an equal spec, and an equal spec has the equal identity, so the
/// identity is computed once per distinct plan rather than once per member,
/// and every member of it shares one `Arc`.
#[derive(Default)]
struct Interner {
    seen: HashMap<blake3::Hash, IdentifiedPlan>,
}

/// A plan's identity and its one shared copy.
type IdentifiedPlan = (String, std::sync::Arc<ParseSpec>);

impl Interner {
    /// `spec` without notes.
    fn intern(&mut self, spec: ParseSpec, method: InferenceMethod, model: Option<&str>) -> Result<IdentifiedPlan> {
        let mut h = blake3::Hasher::new();
        h.update(&serde_json::to_vec(&spec).context("serialising a plan")?);
        h.update(format!("\x1f{method:?}\x1f{model:?}").as_bytes());
        let key = h.finalize();
        if let Some((id, shared)) = self.seen.get(&key) {
            return Ok((id.clone(), shared.clone()));
        }
        let id = crate::plans::spec_id(&spec, method, model)?;
        let shared = std::sync::Arc::new(spec);
        self.seen.insert(key, (id.clone(), shared.clone()));
        Ok((id, shared))
    }
}

/// A member whose plan the lock is to hold.
struct HeldMember {
    /// Index into the lock's members.
    member: usize,
    id: String,
    spec: std::sync::Arc<ParseSpec>,
    method: InferenceMethod,
    model: Option<String>,
    /// The member's whole note list, in order.
    notes: Vec<String>,
}

/// Record each distinct lock-held plan once and point its members at it.
///
/// The entry carries the notes every one of its members begins with; each
/// member keeps only what follows them (`Member::notes`), so the whole list
/// is the entry's notes then the member's, in order and losslessly. For
/// villagerdb that is 121 binding notes stored once and one frame note per
/// file. Every member of a group has the same provenance: the id covers it.
fn hold_plans(members: &mut [Member], held: Vec<HeldMember>) -> Vec<lockfile::LockedSpec> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<HeldMember>> = HashMap::new();
    for h in held {
        match groups.get_mut(&h.id) {
            Some(g) => g.push(h),
            None => {
                order.push(h.id.clone());
                groups.insert(h.id.clone(), vec![h]);
            }
        }
    }
    let mut specs = Vec::with_capacity(order.len());
    for id in order {
        let group = groups.remove(&id).expect("every id has its group");
        let mut shared: &[String] = &group[0].notes;
        for h in &group[1..] {
            let n = shared.iter().zip(&h.notes).take_while(|(a, b)| a == b).count();
            shared = &shared[..n];
        }
        let mut spec = (*group[0].spec).clone();
        spec.notes = shared.to_vec();
        let keep = shared.len();
        for h in &group {
            let m = &mut members[h.member];
            m.spec = Some(id.clone());
            m.notes = h.notes[keep..].to_vec();
            m.plan_check = Some(crate::plans::plan_check(&id, m));
        }
        specs.push(lockfile::LockedSpec {
            id,
            method: group[0].method,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            model: group[0].model.clone(),
            prompt_version: None,
            spec,
        });
    }
    specs
}

/// Was this member's judgement accepted in the previous lock, about the
/// same bytes, for the same reason — and, when the lock held its plan,
/// about that same plan? A lock-held plan's id is what its acceptance was
/// given to, so a different plan now (a sidecar written over it, a
/// re-plan) asks again; the same plan written out as a sidecar (the target
/// switched to `plans = 'sidecars'`) is the same plan and carries. A
/// sidecar-held member is carried exactly as before.
fn carry(previous: Option<&Member>, blake3: &str, review: &Option<String>, identity: Option<&str>) -> bool {
    previous.is_some_and(|m| {
        m.accepted
            && m.blake3 == blake3
            && m.review == *review
            && m.spec.as_deref().is_none_or(|id| identity == Some(id))
    })
}

/// The identity of the plan a member has now, for [`carry`] — computed
/// only when the previous lock held the member's plan, the one case that
/// compares it (it costs a serialisation of the spec).
fn identity_for(
    previous: Option<&Member>,
    held_id: Option<&str>,
    spec: &ParseSpec,
    method: InferenceMethod,
    model: Option<&str>,
) -> Result<Option<String>> {
    if previous.is_none_or(|m| m.spec.is_none()) {
        return Ok(None);
    }
    Ok(Some(match held_id {
        Some(id) => id.to_string(),
        None => crate::plans::spec_id(spec, method, model)?,
    }))
}

/// Declared column -> the file column that supplies it.
///
/// The two columns an `unpivot` makes have no file column: one is the header
/// cells of the unpivoted columns and the other the cells under them, and
/// naming the transform's own output (`jahr<-"jahr"`) would read as a column
/// the file has.
fn bindings(spec: &ParseSpec) -> Vec<SourceBinding> {
    let unpivot = spec.transforms.iter().find_map(|t| match t {
        crate::spec::Transform::Unpivot { value_columns, variable_name, value_name, levels, .. } => {
            Some((value_columns.len(), variable_name, value_name, levels))
        }
        _ => None,
    });
    spec.columns
        .iter()
        .map(|c| {
            let (source, unpivot) = match unpivot {
                Some((n, key, _, _)) if c.source_name() == key => (format!("the header of {n} columns"), Some("header")),
                Some((n, _, value, _)) if c.source_name() == value => (format!("the cells of {n} columns"), Some("cells")),
                // One row of a header in several rows.
                Some((n, _, _, levels)) if levels.iter().any(|l| l.name == c.source_name()) => {
                    let row = levels.iter().find(|l| l.name == c.source_name()).map_or(0, |l| l.row);
                    (format!("header row {row} of {n} columns"), Some("header"))
                }
                _ => (c.source_name().to_string(), None),
            };
            // A column `source_name` makes has no file column either.
            let from_name = spec.transforms.iter().find_map(|t| match t {
                crate::spec::Transform::SectionLabels { into, .. } if into == c.source_name() => Some("section_labels"),
                crate::spec::Transform::SourceName { name, from, .. } if name == c.source_name() => Some(match from {
                    crate::spec::SourcePart::FileName => "file_name",
                    crate::spec::SourcePart::FileStem => "file_stem",
                    crate::spec::SourcePart::Sheet => "sheet",
                    crate::spec::SourcePart::Path => "path",
                    crate::spec::SourcePart::Region => "region",
                }),
                _ => None,
            });
            let source = match from_name {
                Some("section_labels") => "the section labels".to_string(),
                Some("sheet") => "the sheet name".to_string(),
                Some("region") => "the block's number".to_string(),
                Some("path") => "the file's path".to_string(),
                Some(_) => "the file name".to_string(),
                None => source,
            };
            SourceBinding { column: c.name.clone(), source, pointer: c.pointer.clone(), unpivot, from_name }
        })
        .collect()
}

/// A member's typical values for the magnitude check, without the columns
/// read from its name: such a column is one value per member — a year, a
/// branch number — and members differing in it is what it is for.
fn magnitude_profile(spec: &ParseSpec, batch: &datafusion::arrow::record_batch::RecordBatch) -> crate::magnitude::Profile {
    let mut p = crate::magnitude::profile(batch);
    for t in &spec.transforms {
        // A section's label is no measure either, nor is a row of the
        // header: a year over the columns is a key of the member's cells.
        let names: Vec<&String> = match t {
            crate::spec::Transform::SourceName { name, .. }
            | crate::spec::Transform::SectionLabels { into: name, .. } => vec![name],
            crate::spec::Transform::Unpivot { levels, .. } => levels.iter().map(|l| &l.name).collect(),
            _ => Vec::new(),
        };
        for name in names {
            for c in spec.columns.iter().filter(|c| c.source_name() == name) {
                p.medians.remove(&c.name);
                p.short.remove(&c.name);
            }
        }
    }
    p
}

fn provenance_of(method: InferenceMethod, model: Option<String>) -> crate::sidecar::ProvenanceInfo {
    crate::sidecar::ProvenanceInfo { method, model, prompt_version: None, sampled_bytes: None }
}

/// Plan one member afresh: a block of a split file, one sheet of a
/// workbook, or the whole file (where a configured model may be asked for
/// the frame).
async fn plan_member(
    u: &Unit,
    p: &Path,
    target: &Target,
    cfg: &Config,
    progress: Option<&crate::progress::Sink>,
) -> Result<crate::fit::Planned, FitError> {
    let heuristic = |fitted| crate::fit::Planned { fitted, method: InferenceMethod::Heuristic, model: None };
    if let Some(r) = &u.declared {
        return crate::fit::fit_range(p, r, target, cfg.limits).map(heuristic);
    }
    match (&u.window, u.member.sheet.as_deref()) {
        (Some(w), _) => crate::fit::fit_region(p, u.region_sheet.as_deref(), *w, target, cfg.limits).map(heuristic),
        (None, Some(s)) => crate::fit::fit_sheet(p, s, target, cfg.limits).map(heuristic),
        (None, None) => crate::fit::plan(p, target, cfg, progress).await,
    }
}

/// The size of the largest group of the written sidecars that hold one
/// plan, when it reaches [`PLANS_HINT_AT`]. Compared by a fast serialisation
/// with notes cleared — this only decides whether to mention an option.
fn largest_shared_plan(fitted: &[FittedMember], written: &[usize]) -> Option<usize> {
    let mut counts: HashMap<blake3::Hash, usize> = HashMap::new();
    for &i in written {
        let bare = ParseSpec { notes: Vec::new(), ..(*fitted[i].spec).clone() };
        let Ok(bytes) = serde_json::to_vec(&bare) else { continue };
        *counts.entry(blake3::hash(&bytes)).or_default() += 1;
    }
    counts.into_values().max().filter(|n| *n >= PLANS_HINT_AT)
}

/// The CLI's rendering of a pile report — line-compatible with what
/// `tdy fit` printed before the report existed, because scripts and tests
/// read it.
pub fn render_pile_text(r: &PileReport) -> String {
    let mut out = String::new();
    let mut line = |s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    // A pile with sheet members counts members; a plain pile keeps saying
    // "file(s)", which is what its readers and tests have always seen.
    let unit = if r.members.iter().any(|m| m.sheet.is_some() || m.region.is_some()) {
        "member(s)"
    } else {
        "file(s)"
    };
    line(format!(
        "{}: {} {unit} match, {} declared column(s)\n",
        r.target,
        r.members.len(),
        r.declared_columns
    ));

    for m in &r.members {
        let label = match m.via.as_deref() {
            Some("manual") => "  (hand-written spec)",
            Some("llm") => "  (model-framed spec)",
            Some("existing") => "  (existing spec)",
            _ => "",
        };
        match m.status {
            MemberStatus::Fits | MemberStatus::NeedsReview => {
                let sources: Vec<String> = m
                    .sources
                    .iter()
                    .map(|s| match s.unpivot.or(s.from_name) {
                        // Not a header cell of the file, so not quoted as one.
                        Some(_) => format!("{}<-{}", s.column, s.source),
                        None => format!("{}<-{:?}{}", s.column, s.source, s.pointer.as_deref().unwrap_or("")),
                    })
                    .collect();
                let word = match (m.review.is_some(), m.accepted) {
                    (true, true) => "accepted",
                    (true, false) => "REVIEW  ",
                    (false, _) => "fits    ",
                };
                line(format!("  {:<24} {word}{label}  {}", m.name(), sources.join("  ")));
                // Lines the split discarded are not sidecar trivia: with a
                // window applied nothing reads them, so a member that fits
                // says so out loud, accepted or not.
                for n in shown_notes(m) {
                    line(format!("      note: {n}"));
                }
                if let (Some(rv), false) = (&m.review, m.accepted) {
                    line(format!("      REVIEW: {rv}"));
                    line(
                        "      tdy does not accept a value-changing step on its own judgement."
                            .into(),
                    );
                    line(format!("      Accept:  tdy fit {} --accept {}", r.target_file, m.name()));
                }
            }
            MemberStatus::Contradicts => {
                line(format!("  {:<24} CONTRADICTS{label}", m.name()));
                for pr in &m.problems {
                    for l in pr.message.lines() {
                        line(format!("      {l}"));
                    }
                }
            }
            MemberStatus::Gaps => {
                line(format!("  {:<24} GAP", m.name()));
                for n in shown_notes(m) {
                    line(format!("      note: {n}"));
                }
                for pr in &m.problems {
                    for l in pr.message.lines() {
                        line(format!("      {l}"));
                    }
                }
                for p in &m.proposals {
                    line(format!("    `{}` ({}):", p.column, p.want));
                    for l in p.message.lines() {
                        line(format!("      {l}"));
                    }
                }
            }
            MemberStatus::Error => {
                line(format!("  {:<24} ERROR{label}", m.name()));
                for n in shown_notes(m) {
                    line(format!("      note: {n}"));
                }
                for pr in &m.problems {
                    for l in pr.message.lines() {
                        line(format!("      {l}"));
                    }
                }
            }
        }
    }

    line(format!(
        "\n{} of {} {unit} fit `{}`.",
        r.fitted,
        r.members.len(),
        r.target
    ));
    if r.needs_review > 0 {
        line(format!(
            "{} member(s) need a human before they can join. \
             Nothing is wrong with them mechanically — that is the point.",
            r.needs_review
        ));
    }
    if let Some(lp) = &r.lock_plans {
        line(format!(
            "plans: {} member(s) share {} plan(s), held in the lock{}",
            lp.members,
            lp.specs,
            if r.lock_written.is_some() { "" } else { " (none written)" }
        ));
    }
    if let Some(pr) = &r.pruned {
        line(format!(
            "--prune-sidecars: {} moved into the lock{}, {} kept (hand-written), {} kept (differs from \
             the plan this fit proved)",
            pr.moved,
            if r.lock_written.is_some() { " and removed" } else { ", none removed" },
            pr.kept_manual,
            pr.kept_differs
        ));
    }
    if let Some(p) = &r.lock_written {
        line(format!("wrote {p}"));
        line(format!("\nQuery it:  tdy query \"SELECT * FROM dataset('{}')\"", r.target_file));
    }
    if r.dry_run && r.failed == 0 {
        line("--dry-run: no sidecars and no lock written.".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pile(exclude: &str) -> (tempfile::TempDir, Target) {
        let d = tempfile::TempDir::new().unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/sheet_frames_two_fit.xlsx"),
            d.path().join("2025.xlsx"),
        )
        .unwrap();
        let t = d.path().join("monat.tdy.sql");
        std::fs::write(
            &t,
            format!(
                "CREATE TABLE monat (\n  month DATE NOT NULL OPTIONS(matches = 'Datum'),\n  \
                 region TEXT NOT NULL OPTIONS(matches = 'Region'),\n  \
                 amount DECIMAL(14,2) NOT NULL OPTIONS(matches = 'Betrag')\n) \
                 WITH (files = '*.xlsx', date_order = 'dmy'{exclude});\n"
            ),
        )
        .unwrap();
        let target = Target::load(&t).unwrap();
        (d, target)
    }

    /// Expansion is a function of the files and the declaration, so it can be
    /// asked directly: a two-sheet workbook is two members, both carrying the
    /// note that says where they came from.
    #[test]
    fn expansion_turns_a_two_sheet_workbook_into_two_members() {
        let (d, target) = pile("");
        let units =
            expand_units(&["2025.xlsx".to_string()], &target, d.path(), Default::default(), &[]).unwrap();
        let names: Vec<String> = units.iter().map(|u| u.member.name()).collect();
        assert_eq!(names, vec!["2025.xlsx#Q1", "2025.xlsx#Q2"]);
        assert!(units[0].notes[0].contains("of 2 sheets, 2 produce"), "{:?}", units[0].notes);
    }

    #[test]
    fn a_member_exclude_removes_that_member_and_a_miss_is_an_error() {
        let (d, target) = pile(", exclude = '2025.xlsx#Q2'");
        let units =
            expand_units(&["2025.xlsx".to_string()], &target, d.path(), Default::default(), &[]).unwrap();
        assert_eq!(units.iter().map(|u| u.member.name()).collect::<Vec<_>>(), ["2025.xlsx#Q1"]);

        let (d, target) = pile(", exclude = '2025.xlsx#Q9'");
        let err = expand_units(&["2025.xlsx".to_string()], &target, d.path(), Default::default(), &[])
            .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("2025.xlsx#Q9") && msg.contains("2025.xlsx#Q1"), "{msg}");
    }
}
