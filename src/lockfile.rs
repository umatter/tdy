//! Which files are in the dataset, and what was proved about each.
//!
//! A target declares globs. A lock records what those globs *resolved to* the
//! last time somebody ran `tdy fit`, with each member's hash and verdict.
//! Queries read the lock; they never expand a glob.
//!
//! That is the difference between a reproducible dataset and a directory
//! listing. If `dataset()` expanded the glob at query time, the answer would
//! depend on what happens to be in the folder — the same query over the same
//! declaration would return different numbers the morning after an export
//! landed, with nothing to point at. `--frozen` would be unimplementable, and
//! the file that changed the total would be invisible.
//!
//! So a new file arriving is **drift**: `tdy check` reports it and exits
//! non-zero, `dataset()` refuses, and `tdy fit` is what settles it. December's
//! export breaks the build, loudly, instead of silently changing a number.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::target::Target;

/// One file that belongs to the dataset.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    /// Relative to the directory holding the target file, so a checked-out
    /// repo works wherever it is cloned.
    pub path: String,
    /// One sheet of a workbook, when a workbook contributes several
    /// members; absent for a plain member. Two fields rather than a
    /// `path#sheet` string, so a `#` in either name cannot make the lock
    /// ambiguous (`crate::member::MemberRef`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// One of several tables stacked in the file or sheet, counted from 1;
    /// absent for a member covering the whole file or sheet. See
    /// `crate::member::MemberRef::region`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<u32>,
    pub blake3: String,
    pub bytes: u64,
    /// Fingerprint of the *spec*, not the data.
    ///
    /// An acceptance is a judgement about a plan, and the plan lives in the
    /// sidecar. Recording only the file's hash meant a sidecar could be
    /// hand-edited after acceptance — adding a `decimal_shift`, say — and the
    /// dataset would keep running it as accepted. The data had not changed, so
    /// nothing else noticed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub spec_digest: String,
    /// Why this member needed a human's judgement, if it did.
    ///
    /// A plan whose acceptance rests on a *semantic* judgement rather than a
    /// mechanical proof does not run until somebody accepts it. The classic
    /// case is a unit shift: `decimal_shift = -2` is exact, lossless and
    /// self-evidencing, and it is still a claim that this file's numbers mean
    /// something other than what they say. No proof can settle that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// Set by `tdy fit --accept`. Expires on its own: the acceptance lives in
    /// this entry, and drift replaces the entry whenever the file's bytes or
    /// the declaration change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accepted: bool,
    /// The plan this member reads, by id in the lock's spec table — set
    /// only for a `plans = 'lock'` target's member that has no sidecar file.
    /// For such a member this id, not `spec_digest`, is what an acceptance
    /// is tied to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// Notes particular to this member's fit, which follow the shared notes
    /// its spec entry carries — the frame elimination over *this* file, the
    /// split of *this* file. Only a lock-held plan has any here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Ties `spec` to this member and these bytes: blake3 over the plan id,
    /// the path, sheet, region and the file's blake3
    /// (`plans::plan_check`), written when the fit proved the plan for this
    /// member. A `spec =` line is text; without this, pointing a plain member
    /// at a sibling's conforming plan read it with the sibling's frame — a
    /// sidecar's own `source` fingerprint is what prevents that there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_check: Option<String>,
}

impl Member {
    /// The form a person reads and types.
    pub fn name(&self) -> String {
        self.member_ref().name()
    }

    pub fn member_ref(&self) -> crate::member::MemberRef {
        crate::member::MemberRef { path: self.path.clone(), sheet: self.sheet.clone(), region: self.region }
    }

    /// The digest this member's acceptance was given to: its lock-held
    /// plan's id, or its sidecar's fingerprint.
    pub fn recorded_digest(&self) -> &str {
        match &self.spec {
            Some(id) => id,
            None => &self.spec_digest,
        }
    }
}

/// One distinct plan, held once in the lock for every member that uses it.
///
/// The provenance a sidecar's `[provenance]` would carry, less anything
/// about one file or one moment: `created_at` is the lock's own, and
/// `sampled_bytes` is a fact about one file's sample.
#[derive(Debug, Clone, Serialize)]
pub struct LockedSpec {
    /// `plans::spec_id` of `spec`: blake3 of its canonical serialisation
    /// with `notes` cleared.
    pub id: String,
    pub method: crate::spec::InferenceMethod,
    pub tool_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_version: Option<String>,
    /// Laid out as a sidecar's `[spec]` table.
    #[serde(flatten)]
    pub spec: crate::spec::ParseSpec,
}

/// By hand, because `flatten` swallows unknown keys: the entry's own keys
/// are taken out of the table and the rest must be a `ParseSpec` under its
/// own `deny_unknown_fields`, so a key nobody knows is refused here exactly
/// as it is in a sidecar.
impl<'de> Deserialize<'de> for LockedSpec {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let mut t = toml::Table::deserialize(d)?;
        let mut text = |k: &str, required: bool| -> std::result::Result<Option<String>, D::Error> {
            match t.remove(k) {
                Some(toml::Value::String(s)) => Ok(Some(s)),
                Some(other) => Err(D::Error::custom(format!("`{k}` must be a string, not {other}"))),
                None if required => Err(D::Error::custom(format!("a [[spec]] entry needs `{k}`"))),
                None => Ok(None),
            }
        };
        let id = text("id", true)?.unwrap_or_default();
        let method = text("method", true)?.unwrap_or_default();
        let tool_version = text("tool_version", true)?.unwrap_or_default();
        let model = text("model", false)?;
        let prompt_version = text("prompt_version", false)?;
        let method = crate::spec::InferenceMethod::deserialize(toml::Value::String(method)).map_err(D::Error::custom)?;
        let spec = crate::spec::ParseSpec::deserialize(toml::Value::Table(t))
            .map_err(|e| D::Error::custom(format!("plan {id}: {e}")))?;
        Ok(LockedSpec { id, method, tool_version, model, prompt_version, spec })
    }
}

/// The resolved membership of a dataset.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub lock_version: u32,
    /// The dataset's name, for a readable error when the wrong lock is found.
    pub target: String,
    /// Fingerprint of the target's *meaning* — see [`target_hash`].
    pub target_hash: String,
    pub tool_version: String,
    pub created_at: String,
    /// The distinct plans of a `plans = 'lock'` target's members. Empty —
    /// and absent from the file — otherwise.
    #[serde(default, rename = "spec", skip_serializing_if = "Vec::is_empty")]
    pub specs: Vec<LockedSpec>,
    #[serde(default, rename = "member")]
    pub members: Vec<Member>,
}

/// The version of a lock that holds no plans: what tdy has always written.
pub const LOCK_VERSION: u32 = 1;
/// The version of a lock with a spec table. This build refuses a version it
/// does not know by number; 0.3.x, which parsed the whole lock first, fails
/// on the `spec` field it does not know before it reads the version.
pub const LOCK_VERSION_PLANS: u32 = 2;

/// `sales.tdy.sql` -> `sales.tdy.lock`
pub fn lock_path(target_file: &Path) -> PathBuf {
    let mut p = target_file.to_path_buf();
    let stem = target_file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let base = stem.strip_suffix(".sql").unwrap_or(&stem).to_string();
    p.set_file_name(format!("{base}.lock"));
    p
}

/// A fingerprint of what the target *means*, not of its bytes.
///
/// Comments and whitespace are where a target file gets most of its edits —
/// the point of writing it in SQL is that it reads like documentation — and
/// invalidating every member's proof because somebody clarified a comment
/// would train people to ignore the invalidation. So this hashes the
/// declaration: the name, each column's name, type, nullability and match
/// list, and the options that change how planning happens.
pub fn target_hash(t: &Target) -> String {
    let mut h = blake3::Hasher::new();
    h.update(t.name.as_bytes());
    for c in &t.columns {
        h.update(b"\x1fcol");
        h.update(c.name.as_bytes());
        h.update(format!("{:?}", c.dtype).as_bytes());
        h.update(if c.nullable { b"?" } else { b"!" });
        // A fill declared or retracted changes what queries return for a
        // member that lacks the column, so it must void the proofs.
        h.update(if c.if_missing_null { b"~" } else { b"." });
        // Everything below was added after 0.2.0, and each is hashed only
        // when declared: absent, nothing is hashed, so a target declaring
        // none of them hashes exactly as 0.2.0 hashed it and every lock
        // written before these options existed keeps its proofs
        // (`a_target_without_the_new_options_hashes_as_0_2_0_did`). Each
        // marker sits inside its column's segment, so a declaration stays
        // attributable to the column that made it.
        if c.round {
            h.update(b"r");
        }
        // A declared reading changes what a value means: 45 is 1945 or 2045,
        // 45000 is a count or a date.
        if let Some(p) = c.year_pivot {
            h.update(format!("y{p}").as_bytes());
        }
        if let Some(u) = c.epoch {
            h.update(format!("e{u:?}").as_bytes());
        }
        // Where inside a JSON value the column's value lives is what the
        // column means: `/nh/sellPrice` and `/nl/sellPrice` are two prices.
        if let Some(p) = &c.pointer {
            h.update(format!("p{p:?}").as_bytes());
        }
        // A declared wide reading decides which members can be planned at all
        // and what their header cells and cells mean.
        if let Some(w) = c.from {
            h.update(format!("w{w:?}").as_bytes());
        }
        // Which row of a header in several rows a key is. Hashed only when
        // declared, so no existing lock moves.
        if let Some(r) = c.header_row {
            h.update(format!("\x1dr{r}").as_bytes());
        }
        for k in &c.keys {
            // Its own separator: `\x1f` + "k2021" is also how a `matches`
            // entry spelled `k2021` hashes.
            h.update(b"\x1e");
            h.update(k.as_bytes());
        }
        // A declared missing-value token turns a value (or a refusal) into
        // a NULL.
        for n in &c.na_values {
            h.update(b"\x1dn");
            h.update(n.as_bytes());
        }
        // Reading a column untrimmed changes its values; hashed only when
        // declared, so no existing lock moves.
        if c.keep_whitespace {
            h.update(b"\x1dw");
        }
        // The layouts a date column is read with decide its values.
        for f in &c.formats {
            h.update(b"\x1dF");
            h.update(f.as_bytes());
        }
        // Which part of a member's name a column is, and what of it.
        if let Some(src) = &c.source {
            h.update(b"\x1dS");
            h.update(src.declared().as_bytes());
        }
        // Which rows are labels and not records, and what of each is the value.
        if let Some(sec) = &c.sections {
            h.update(b"\x1dL");
            h.update(sec.declared().as_bytes());
        }
        for m in &c.matches {
            h.update(b"\x1f");
            h.update(m.as_bytes());
        }
    }
    for f in &t.files {
        h.update(b"\x1ff");
        h.update(f.as_bytes());
    }
    for f in &t.exclude {
        h.update(b"\x1fx");
        h.update(f.as_bytes());
    }
    h.update(
        format!(
            "{:?}{:?}{:?}{:?}{:?}",
            t.match_mode, t.date_order, t.verify, t.timezone, t.decimal_separator
        )
        .as_bytes(),
    );
    // Turning provenance on adds two columns to what every query sees, so the
    // proofs taken against the narrower shape are no longer about this
    // dataset. Hashed only when on, for the reason above.
    if t.provenance {
        h.update(b"\x1fprovenance");
    }
    // Which sheet is read is which table is read. Hashed only when declared,
    // so no existing lock moves.
    if let Some(s) = &t.sheet {
        h.update(b"\x1fsheet\x1e");
        h.update(s.as_bytes());
    }
    // Which cells are read, and as how many members. Hashed only when
    // declared.
    if !t.ranges.is_empty() {
        h.update(b"\x1franges\x1e");
        h.update(t.ranges.join(",").as_bytes());
    }
    // What a text member's bytes are read as is what its text is. Hashed
    // only when declared.
    if let Some(e) = &t.encoding {
        h.update(b"\x1fencoding\x1e");
        h.update(e.as_bytes());
    }
    // What kind of file a member is read as. Hashed only when declared.
    if let Some(f) = t.format {
        h.update(b"\x1fformat\x1e");
        h.update(f.label().as_bytes());
    }
    // How many rows a member's header spans is which rows are records.
    // Hashed only when declared.
    if let Some(n) = t.header_rows {
        h.update(format!("\x1fheader_rows\x1e{n}").as_bytes());
    }
    format!("b3:{}", h.finalize().to_hex())
}

impl Lock {
    pub fn load(target_file: &Path) -> Result<Option<Lock>> {
        let p = lock_path(target_file);
        if !p.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&p)
            .with_context(|| format!("cannot read {}", p.display()))?;
        // The version is read first, on its own, so a lock from a newer tdy
        // is refused by number rather than by whichever of its fields this
        // build happens not to know.
        #[derive(Deserialize)]
        struct Version {
            lock_version: u32,
        }
        let v: Version = toml::from_str(&text)
            .with_context(|| format!("{} is not a valid lock file", p.display()))?;
        if v.lock_version != LOCK_VERSION && v.lock_version != LOCK_VERSION_PLANS {
            anyhow::bail!(
                "{} was written by a different version of tdy (lock_version {}, this build \
                 understands {LOCK_VERSION} and {LOCK_VERSION_PLANS}). Re-run `tdy fit`.",
                p.display(),
                v.lock_version
            );
        }
        let lock: Lock = toml::from_str(&text)
            .with_context(|| format!("{} is not a valid lock file", p.display()))?;
        lock.check_plans().with_context(|| format!("{} is not a valid lock file", p.display()))?;
        Ok(Some(lock))
    }

    /// `lock_version = 2` exactly when there is a spec table to read.
    pub fn version_for(specs: &[LockedSpec]) -> u32 {
        if specs.is_empty() {
            LOCK_VERSION
        } else {
            LOCK_VERSION_PLANS
        }
    }

    /// The spec table and the members that name it agree: the version says
    /// whether there is a table, ids are unique, and every member's `spec`
    /// names an entry. A lock is text, and a member naming a plan the lock
    /// does not hold would otherwise surface as a confusing failure later.
    fn check_plans(&self) -> Result<()> {
        let names_a_plan = self.members.iter().any(|m| m.spec.is_some());
        if self.lock_version == LOCK_VERSION && (!self.specs.is_empty() || names_a_plan) {
            anyhow::bail!(
                "lock_version 1 holds no plans, and this lock has a spec table or a member naming \
                 one. Re-run `tdy fit`."
            );
        }
        let mut ids: BTreeSet<&str> = BTreeSet::new();
        for e in &self.specs {
            if !ids.insert(e.id.as_str()) {
                anyhow::bail!("the plan {} is listed twice. Re-run `tdy fit`.", e.id);
            }
        }
        for m in &self.members {
            if let Some(id) = &m.spec {
                if !ids.contains(id.as_str()) {
                    anyhow::bail!(
                        "member {} names plan {id} and the lock holds no such plan. Re-run `tdy fit`.",
                        m.name()
                    );
                }
            }
        }
        Ok(())
    }

    /// The spec table entry with this id.
    pub fn spec(&self, id: &str) -> Option<&LockedSpec> {
        self.specs.iter().find(|e| e.id == id)
    }

    pub fn save(&self, target_file: &Path) -> Result<PathBuf> {
        let p = lock_path(target_file);
        let body = format!(
            "# Written by `tdy fit`. Reviewed in git, never hand-edited.\n\
             # Membership is recorded here rather than expanded from the target's globs at\n\
             # query time, so the same query over the same files gives the same answer and a\n\
             # new export is drift rather than a silently different number.\n\
             # On a merge conflict, do not hand-merge: this file is derived state, and\n\
             # `tdy fit <TARGET>` regenerates it from the declaration and the files on disk.\n\n{}",
            toml::to_string_pretty(self).context("serialising the lock")?
        );
        crate::fileio::atomic_write(&p, &body)?;
        Ok(p)
    }

    pub fn member(&self, path: &str, sheet: Option<&str>, region: Option<u32>) -> Option<&Member> {
        self.members
            .iter()
            .find(|m| m.path == path && m.sheet.as_deref() == sheet && m.region == region)
    }
}

/// How the world differs from what the lock recorded.
#[derive(Debug, Clone, PartialEq)]
pub enum Drift {
    /// A file matches the target's globs and is not in the lock.
    Added(String),
    /// A file is in the lock and no longer on disk.
    Removed(String),
    /// A file's contents changed since it was fitted — one drift for the
    /// file, covering every member of it.
    Changed(String),
    /// The declaration itself changed, so every member's proof is void.
    TargetChanged,
    /// The same member is listed twice.
    Duplicated(String),
    /// One file is listed both whole and by sheet, so its rows would be read
    /// twice — once entire, once per sheet.
    MixedGranularity(String),
    /// The data is unchanged but its spec was edited after it was fitted.
    SpecEdited(String),
    /// The lock holds this member's plan, and a sidecar has since appeared
    /// beside it — which would be read instead, a plan nobody proved here.
    SidecarOverrides(String),
}

/// Fingerprint of a member's spec, as stored in its sidecar.
///
/// Empty when the sidecar cannot be read: a missing spec is reported by the
/// dataset's own load, and inventing a digest here would turn that into a
/// confusing drift message instead.
pub fn spec_digest(data_file: &Path) -> String {
    spec_digest_for(data_file, None, None)
}

/// Fingerprint of a member's spec, as stored in its sidecar — a workbook
/// member's sidecar is per sheet, and a stacked member's is per region
/// (`sidecar::sidecar_path_for`), so both must be named to find the right
/// one.
///
/// A plan held in the lock has no such file; its digest is its id, and
/// [`crate::plans::Plans::current_digest`] is the one function that says
/// which applies to a member.
pub fn spec_digest_for(data_file: &Path, sheet: Option<&str>, region: Option<u32>) -> String {
    crate::plans::sidecar_digest(data_file, sheet, region)
}

impl Drift {
    pub fn message(&self) -> String {
        match self {
            Drift::Added(p) => format!(
                "{p} matches this dataset and is not in the lock — run `tdy fit` to plan it"
            ),
            Drift::Removed(p) => format!(
                "{p} is in the lock and no longer on disk — run `tdy fit` to drop it"
            ),
            Drift::Changed(p) => format!(
                "{p} has changed since it was fitted — run `tdy fit` to re-plan it"
            ),
            Drift::Duplicated(p) => {
                format!("{p} is listed twice in the lock — run `tdy fit` to rebuild it")
            }
            Drift::MixedGranularity(p) => format!(
                "{p} is listed both whole and in parts (by sheet or by region), so its rows \
                 would be read twice — run `tdy fit` to rebuild it"
            ),
            Drift::SpecEdited(p) => format!(
                "{p}'s spec was edited after it was accepted — the acceptance was given to \
                 the plan as it read then. Re-accept it:  tdy fit <TARGET> --accept {p}"
            ),
            Drift::SidecarOverrides(p) => format!(
                "a sidecar now overrides the lock's plan for {p} — run `tdy fit` to record it \
                 (or remove the sidecar to keep the lock's)"
            ),
            Drift::TargetChanged => {
                "the target declaration changed, so every member must be re-fitted — \
                 run `tdy fit`"
                    .to_string()
            }
        }
    }
}

/// Compare the lock against the files the target's globs resolve to now.
pub fn drift(lock: &Lock, target: &Target, target_file: &Path) -> Result<Vec<Drift>> {
    let mut out = Vec::new();
    if lock.target_hash != target_hash(target) {
        // Everything downstream is void, and listing per-file drift on top
        // would be noise about proofs that no longer mean anything.
        return Ok(vec![Drift::TargetChanged]);
    }

    let dir = target_dir(target_file);
    let on_disk = resolve(target, target_file)?;
    // Built only if an accepted member needs its plan's digest: it parses
    // and identifies the lock's spec table, once per distinct plan.
    let mut plans: Option<crate::plans::Plans> = None;
    let locked_files: BTreeSet<&str> = lock.members.iter().map(|m| m.path.as_str()).collect();

    // Two sheets of one workbook, or two regions of one file, are distinct
    // members; the same (path, sheet, region) twice would be read twice.
    {
        let mut seen: BTreeSet<(&str, Option<&str>, Option<u32>)> = BTreeSet::new();
        for m in &lock.members {
            if !seen.insert((m.path.as_str(), m.sheet.as_deref(), m.region)) {
                out.push(Drift::Duplicated(m.name()));
            }
        }
    }

    for rel in &on_disk {
        if locked_files.contains(rel.as_str()) {
            continue;
        }
        // A file every one of whose members the declaration excludes by name
        // is accounted for: it is absent from the lock *because* the target
        // says so, and reporting it as `Added` on every query would make a
        // deliberate exclusion look like unplanned drift for ever.
        let excluded_by_ref = target
            .exclude
            .iter()
            .any(|x| x.strip_prefix(rel.as_str()).is_some_and(|s| s.starts_with('#')));
        if !excluded_by_ref {
            out.push(Drift::Added(rel.clone()));
        }
    }

    // Per file: the hash covers every sheet, so a renamed, added or edited
    // sheet is one `Changed` on the file, and the refit rediscovers the
    // sheet set. Members are grouped by path, in lock order.
    let mut by_file: Vec<(&str, Vec<&Member>)> = Vec::new();
    for m in &lock.members {
        match by_file.iter_mut().find(|(p, _)| *p == m.path.as_str()) {
            Some((_, ms)) => ms.push(m),
            None => by_file.push((m.path.as_str(), vec![m])),
        }
    }
    for (path, members) in by_file {
        // A whole-file member covers every sheet the file has, so listing it
        // beside a sheet member of the same file reads those rows twice and
        // sums to a plausible wrong number. `fit` cannot produce this — a
        // file is expanded or it is not — but a lock is a text file. The
        // same is true one level down: within one (path, sheet) — including
        // the file's own "no sheet" group — a member covering the whole of
        // it beside one or more members covering only a region of it reads
        // rows twice again, grouped by (path, sheet) because a sheet's
        // regions and another sheet's regions must never be confused.
        let has_whole_file = members.iter().any(|m| m.sheet.is_none() && m.region.is_none());
        let has_sheet_members = members.iter().any(|m| m.sheet.is_some());
        let has_region_mix = {
            let mut by_sheet: Vec<(Option<&str>, Vec<&Member>)> = Vec::new();
            for m in &members {
                match by_sheet.iter_mut().find(|(s, _)| *s == m.sheet.as_deref()) {
                    Some((_, ms)) => ms.push(m),
                    None => by_sheet.push((m.sheet.as_deref(), vec![m])),
                }
            }
            by_sheet.iter().any(|(_, ms)| {
                ms.iter().any(|m| m.region.is_none()) && ms.iter().any(|m| m.region.is_some())
            })
        };
        if (has_whole_file && has_sheet_members) || has_region_mix {
            out.push(Drift::MixedGranularity(path.to_string()));
        }
        let p = dir.join(path);
        if !p.exists() {
            out.push(Drift::Removed(path.to_string()));
            continue;
        }
        let (hash, bytes) = crate::sidecar::hash_file(&p)?;
        if members.iter().any(|m| hash != m.blake3 || bytes != m.bytes) {
            out.push(Drift::Changed(path.to_string()));
            continue;
        }
        // The spec is the thing that was reviewed, so it is the thing whose
        // change must invalidate the review.
        //
        // Only for an *accepted* member. A sidecar is a human assertion about
        // specific bytes and tdy honours it — `fit` keeps a hand-written spec
        // rather than replanning it — so an edit is not by itself drift, and
        // conformance plus the dry run still gate it on every load. What an
        // edit must not survive is an acceptance, because the acceptance was
        // given to the spec as it read then.
        // The digest is the sidecar's when the member has one, and the lock
        // entry's identity, recomputed, when the lock holds its plan — so a
        // sidecar written over a lock-held plan, or an edited spec table,
        // retracts an acceptance exactly as an edited sidecar does.
        // A lock-held member's sidecar is read in place of the plan the lock
        // names (the sidecar file wins), so one appearing since the fit is a
        // plan the lock never proved: one `exists()` per lock-held member.
        for m in &members {
            if m.spec.is_some() && crate::sidecar::sidecar_path_for(&p, m.sheet.as_deref(), m.region).exists() {
                out.push(Drift::SidecarOverrides(m.name()));
            }
        }
        for m in members {
            let recorded = m.recorded_digest();
            if m.accepted && !recorded.is_empty() {
                let plans = plans.get_or_insert_with(|| crate::plans::Plans::new(target_file, Some(lock)));
                if plans.current_digest(&p, m) != recorded {
                    out.push(Drift::SpecEdited(m.name()));
                }
            }
        }
    }
    Ok(out)
}

/// The directory a target's globs are relative to.
pub fn target_dir(target_file: &Path) -> PathBuf {
    // `Path::parent` of a bare filename is `Some("")`, not `None`, and
    // `read_dir("")` fails — so `tdy fit sales.tdy.sql` from inside the data
    // directory resolved to no members at all, which made every drift check
    // vacuously pass.
    match target_file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Files the target's globs match now, relative to the target's directory,
/// in sorted order.
///
/// Sorted because the union reads members in this order and the row order of
/// a dataset must not depend on how a directory happens to be laid out.
pub fn resolve(target: &Target, target_file: &Path) -> Result<Vec<String>> {
    resolve_excluded(target, target_file).map(|(rels, _)| rels)
}

/// What the glob pass removed: each `(exclude entry, relative path)` pair,
/// so the member-reference pass can tell an entry that already removed a
/// file from one that names nothing.
pub type ExcludeRemovals = Vec<(String, String)>;

/// The same, plus which `exclude` entry removed which file.
///
/// `exclude` is applied twice — here as a glob over file names, and again in
/// `report::expand_units` as an exact member reference, which is the only
/// place a member reference *can* be applied. One entry can match in both
/// passes (`report.csv#2` is a file's name and block 2 of `report.csv`), and
/// then it drops two different things at once. The caller cannot see that
/// without knowing what this pass removed, and a second directory walk to
/// find out would be a walk that could disagree with this one.
pub fn resolve_excluded(
    target: &Target,
    target_file: &Path,
) -> Result<(Vec<String>, ExcludeRemovals)> {
    let dir = target_dir(target_file);
    let mut out: BTreeSet<String> = BTreeSet::new();

    for pat in &target.files {
        let (sub, name_pat) = split_pattern(pat);
        let search = if sub.is_empty() { dir.clone() } else { dir.join(&sub) };
        let msub = member_dir(&dir, &sub);
        let Ok(rd) = std::fs::read_dir(&search) else { continue };
        for e in rd.flatten() {
            if !e.path().is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if !matches_glob(&name_pat, &name) {
                continue;
            }
            // A sidecar or a lock beside the data is not data.
            if name.ends_with(".tdy.toml") || name.ends_with(".tdy.lock") || name.ends_with(".tdy.sql") {
                continue;
            }
            let rel = if msub.is_empty() { name.clone() } else { format!("{msub}/{name}") };
            out.insert(rel);
        }
    }

    let mut removed: Vec<(String, String)> = Vec::new();
    for pat in &target.exclude {
        let (sub, name_pat) = split_pattern(pat);
        let sub = member_dir(&dir, &sub);
        out.retain(|rel| {
            let (rsub, rname) = split_pattern(rel);
            // An exclude naming no directory applies to every directory —
            // `exclude = '*-draft.csv'` should mean what it says, and
            // requiring it to repeat the files= prefix made it silently do
            // nothing.
            let dir_matches = sub.is_empty() || rsub == sub;
            let hit = dir_matches && matches_glob(&name_pat, &rname);
            if hit {
                removed.push((pat.clone(), rel.clone()));
            }
            !hit
        });
    }

    Ok((out.into_iter().collect(), removed))
}

/// One pattern against one directory, for a caller with no shell in front of
/// it (the console). `*` and `?` in the final path segment only, the same
/// matcher `files =` uses, so a glob means the same thing in both places.
///
/// A literal (no `*`/`?`) is returned as-is whether or not it exists: the
/// command that opens it reports "file not found", which is more useful than
/// "no match". Sidecars and locks are never data, so they are skipped even
/// when `*` would match them.
pub fn expand_glob(dir: &Path, pattern: &str) -> Result<Vec<PathBuf>> {
    let (sub, name_pat) = split_pattern(pattern);
    let search = if sub.is_empty() { dir.to_path_buf() } else { dir.join(&sub) };
    if !name_pat.contains(['*', '?']) {
        return Ok(vec![search.join(&name_pat)]);
    }
    let mut out: BTreeSet<PathBuf> = BTreeSet::new();
    let rd = std::fs::read_dir(&search)
        .with_context(|| format!("cannot read directory {}", search.display()))?;
    for e in rd.flatten() {
        if !e.path().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !matches_glob(&name_pat, &name) {
            continue;
        }
        if name.ends_with(".tdy.toml") || name.ends_with(".tdy.lock") {
            continue;
        }
        out.insert(search.join(name));
    }
    Ok(out.into_iter().collect())
}

/// `exports/2025-*.csv` -> ("exports", "2025-*.csv")
/// A glob's directory as member paths spell it: relative to the target's
/// directory `dir` whenever it lies inside it, however the glob spelled it
/// (`/abs/acc/*.csv` beside a target in `/abs/acc`, or `./*.csv`). Members
/// are named relative to the target — that is what `--accept`, `exclude`
/// and the report name them by — and an absolute glob made them absolute
/// paths nothing typed could meet. A plain relative directory (`exports`)
/// keeps its spelling, as does one outside the target's or one that does
/// not exist.
fn member_dir(dir: &Path, sub: &str) -> String {
    use std::path::Component;
    if Path::new(sub).components().all(|c| matches!(c, Component::Normal(_))) {
        return sub.to_string();
    }
    if let (Ok(s), Ok(d)) = (dir.join(sub).canonicalize(), dir.canonicalize()) {
        if let Ok(rel) = s.strip_prefix(&d) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    sub.to_string()
}

fn split_pattern(p: &str) -> (String, String) {
    match p.rsplit_once('/') {
        Some((dir, name)) => (dir.to_string(), name.to_string()),
        None => (String::new(), p.to_string()),
    }
}

/// `*` and `?` against a file name. Deliberately not a full glob library: a
/// dataset's members live beside its target, and `**` recursion would make
/// membership depend on a directory tree nobody is looking at.
fn matches_glob(pat: &str, name: &str) -> bool {
    // Iterative, with a single remembered star. The recursive version branched
    // at every `*` and took exponential time on a pattern like `*a*a*a*a*b`
    // against a long run of `a`s — a filename nobody would write on purpose,
    // but `files=` is user input and a glob is not a place to hang. This is the
    // standard one-star backtrack: O(pattern x name) worst case, linear in
    // practice, and it cannot overflow the stack.
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    // Where to resume if the current star turns out to have eaten too little.
    let mut star: Option<(usize, usize)> = None;

    loop {
        if ni < n.len() && pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            // Give the star one more character and try again from there.
            if sn >= n.len() {
                return false;
            }
            star = Some((sp, sn + 1));
            pi = sp + 1;
            ni = sn + 1;
        } else {
            return false;
        }
        if ni == n.len() {
            // Trailing stars match nothing, which is still a match.
            return p[pi..].iter().all(|c| *c == '*');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(sql: &str) -> Target {
        Target::parse(sql).unwrap()
    }

    fn m(path: &str, sheet: Option<&str>) -> Member {
        Member {
            path: path.into(),
            sheet: sheet.map(str::to_string),
            region: None,
            blake3: "b3:x".into(),
            bytes: 1,
            spec_digest: String::new(),
            review: None,
            accepted: false,
            spec: None,
            notes: Vec::new(),
            plan_check: None,
        }
    }

    #[test]
    fn a_sheet_member_round_trips_through_toml_and_a_plain_one_writes_no_sheet() {
        let lock = Lock {
            lock_version: LOCK_VERSION,
            target: "t".into(),
            target_hash: "b3:t".into(),
            tool_version: "0".into(),
            created_at: "now".into(),
            specs: Vec::new(),
            members: vec![m("a.xlsx", Some("Q1")), m("b.csv", None)],
        };
        let text = toml::to_string_pretty(&lock).unwrap();
        assert!(text.contains("sheet = \"Q1\""), "{text}");
        assert_eq!(text.matches("sheet =").count(), 1, "a plain member writes no sheet:\n{text}");
        let back: Lock = toml::from_str(&text).unwrap();
        assert_eq!(back.members[0].sheet.as_deref(), Some("Q1"));
        assert_eq!(back.members[0].name(), "a.xlsx#Q1");
        assert_eq!(back.members[1].name(), "b.csv");
        assert!(back.member("a.xlsx", Some("Q1"), None).is_some());
        assert!(back.member("a.xlsx", None, None).is_none(), "the plain member of that file does not exist");
    }

    /// A file listed both whole and by sheet would be read twice — once
    /// entire, once per sheet — and the sum would be plausible.
    #[test]
    fn a_file_listed_both_whole_and_by_sheet_is_drift() {
        let d = tempfile::TempDir::new().unwrap();
        let book = d.path().join("book.xlsx");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/sheet_frames_two_fit.xlsx"),
            &book,
        )
        .unwrap();
        let t = d.path().join("t.tdy.sql");
        std::fs::write(&t, "CREATE TABLE t (region TEXT) WITH (files = '*.xlsx');").unwrap();
        let target = crate::target::Target::load(&t).unwrap();
        let (hash, bytes) = crate::sidecar::hash_file(&book).unwrap();
        let fresh = |sheet: Option<&str>| Member {
            blake3: hash.clone(),
            bytes,
            ..m("book.xlsx", sheet)
        };
        let lock = Lock {
            lock_version: LOCK_VERSION,
            target: "t".into(),
            target_hash: target_hash(&target),
            tool_version: "0".into(),
            created_at: "now".into(),
            specs: Vec::new(),
            members: vec![fresh(None), fresh(Some("Q1"))],
        };
        let d1 = drift(&lock, &target, &t).unwrap();
        assert!(
            matches!(&d1[..], [Drift::MixedGranularity(n)] if n == "book.xlsx"),
            "{d1:?}"
        );
        assert!(d1[0].message().contains("whole") && d1[0].message().contains("sheet"), "{}", d1[0].message());
    }

    /// Two sheets of one workbook are two members; the same sheet twice is a
    /// duplicate. And a changed workbook is one `Changed`, not one per sheet.
    #[test]
    fn drift_is_per_file_and_duplication_is_per_sheet() {
        let d = tempfile::TempDir::new().unwrap();
        let book = d.path().join("book.xlsx");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/sheet_frames_two_fit.xlsx"),
            &book,
        )
        .unwrap();
        let t = d.path().join("t.tdy.sql");
        std::fs::write(&t, "CREATE TABLE t (region TEXT) WITH (files = '*.xlsx');").unwrap();
        let target = crate::target::Target::load(&t).unwrap();
        let (hash, bytes) = crate::sidecar::hash_file(&book).unwrap();
        let fresh = |sheet: &str| Member { blake3: hash.clone(), bytes, ..m("book.xlsx", Some(sheet)) };
        let mut lock = Lock {
            lock_version: LOCK_VERSION,
            target: "t".into(),
            target_hash: target_hash(&target),
            tool_version: "0".into(),
            created_at: "now".into(),
            specs: Vec::new(),
            members: vec![fresh("Q1"), fresh("Q2")],
        };
        assert!(drift(&lock, &target, &t).unwrap().is_empty(), "two sheets of one file are two members");

        lock.members.push(fresh("Q1"));
        let d1 = drift(&lock, &target, &t).unwrap();
        assert!(matches!(&d1[..], [Drift::Duplicated(n)] if n == "book.xlsx#Q1"), "{d1:?}");
        lock.members.pop();

        // Two regions of one file are two members too — no drift.
        let fresh_region = |region: u32| Member { blake3: hash.clone(), bytes, region: Some(region), ..m("book.xlsx", None) };
        let region_lock = Lock {
            lock_version: LOCK_VERSION,
            target: "t".into(),
            target_hash: target_hash(&target),
            tool_version: "0".into(),
            created_at: "now".into(),
            specs: Vec::new(),
            members: vec![fresh_region(1), fresh_region(2)],
        };
        assert!(drift(&region_lock, &target, &t).unwrap().is_empty(), "two regions of one file are two members");

        // A whole-file member plus a region member of the same file reads
        // its rows twice, exactly as a whole-file-plus-sheet mix would.
        let mixed_lock = Lock {
            members: vec![Member { blake3: hash.clone(), bytes, ..m("book.xlsx", None) }, fresh_region(1)],
            ..region_lock
        };
        let dm = drift(&mixed_lock, &target, &t).unwrap();
        assert!(matches!(&dm[..], [Drift::MixedGranularity(n)] if n == "book.xlsx"), "{dm:?}");
        // The message must not claim "by sheet" for a whole-file/region mix,
        // which never involved a sheet at all.
        assert!(
            dm[0].message().contains("whole") && dm[0].message().contains("region"),
            "{}",
            dm[0].message()
        );

        // Touch the workbook: every sheet member's proof is void, said once.
        let mut bytes_on_disk = std::fs::read(&book).unwrap();
        bytes_on_disk.push(0);
        std::fs::write(&book, bytes_on_disk).unwrap();
        let d2 = drift(&lock, &target, &t).unwrap();
        assert_eq!(d2, vec![Drift::Changed("book.xlsx".into())], "{d2:?}");
    }

    #[test]
    fn a_region_member_round_trips_and_mixed_granularity_covers_regions() {
        let mut r2 = m("report.csv", None);
        r2.region = Some(2);
        let lock = Lock { lock_version: LOCK_VERSION, target: "t".into(), target_hash: "b3:t".into(), tool_version: "0".into(), created_at: "now".into(), specs: Vec::new(), members: vec![r2.clone(), m("b.csv", None)] };
        let text = toml::to_string_pretty(&lock).unwrap();
        assert_eq!(text.matches("region = 2").count(), 1, "{text}");
        let back: Lock = toml::from_str(&text).unwrap();
        assert_eq!(back.members[0].name(), "report.csv#2");
        assert!(back.member("report.csv", None, Some(2)).is_some());
        assert!(back.member("report.csv", None, None).is_none());
    }

    #[test]
    fn glob_matching_is_ordinary() {
        assert!(matches_glob("2025-*.csv", "2025-01.csv"));
        assert!(matches_glob("*.csv", "a.csv"));
        assert!(matches_glob("*", "anything"));
        assert!(matches_glob("2025-??.csv", "2025-01.csv"));
        assert!(!matches_glob("2025-*.csv", "2024-01.csv"));
        assert!(!matches_glob("2025-??.csv", "2025-1.csv"));
        assert!(!matches_glob("*.csv", "a.csv.bak"));
        // A pattern with several stars must not blow up.
        assert!(matches_glob("*-*-*.csv", "a-b-c.csv"));
    }

    /// The recursive matcher branched at every star and took exponential time
    /// on this. `files=` is user input, and a glob is not a place to hang.
    #[test]
    fn a_pathological_glob_does_not_hang() {
        let name = "a".repeat(64);
        let t = std::time::Instant::now();
        assert!(!matches_glob("*a*a*a*a*a*a*a*b", &name));
        assert!(matches_glob("*a*a*a*a*a*a*a*a", &name));
        assert!(t.elapsed() < std::time::Duration::from_millis(100), "{:?}", t.elapsed());
    }

    /// `Path::parent` of a bare filename is `Some("")`, not `None`, and
    /// `read_dir("")` fails — so a target named without a directory resolved
    /// to no members and every drift check passed vacuously.
    #[test]
    fn a_bare_target_filename_has_a_usable_directory() {
        assert_eq!(target_dir(Path::new("sales.tdy.sql")), PathBuf::from("."));
        assert_eq!(target_dir(Path::new("d/sales.tdy.sql")), PathBuf::from("d"));
    }

    #[test]
    fn the_lock_path_sits_beside_the_target() {
        assert_eq!(
            lock_path(Path::new("exports/sales.tdy.sql")),
            PathBuf::from("exports/sales.tdy.lock")
        );
    }

    /// A comment is where a SQL target gets most of its edits — the point of
    /// writing it in SQL is that it reads like documentation. Invalidating
    /// twelve proofs because someone clarified one would train people to
    /// ignore the invalidation.
    #[test]
    fn the_target_hash_ignores_comments_and_layout() {
        let a = t("CREATE TABLE s (a TEXT NOT NULL) WITH (files='x.csv')");
        let b = t("-- a comment nobody should be punished for\n\
                   CREATE TABLE s (\n  a   TEXT   NOT NULL\n)\nWITH (files = 'x.csv');");
        assert_eq!(target_hash(&a), target_hash(&b));
    }

    /// …but anything that changes what the dataset *is* must invalidate it.
    #[test]
    fn the_target_hash_moves_when_the_declaration_does() {
        let base = t("CREATE TABLE s (a TEXT NOT NULL) WITH (files='x.csv')");
        for changed in [
            "CREATE TABLE s (a TEXT NULL) WITH (files='x.csv')",
            "CREATE TABLE s (a BIGINT NOT NULL) WITH (files='x.csv')",
            "CREATE TABLE s (b TEXT NOT NULL) WITH (files='x.csv')",
            "CREATE TABLE other (a TEXT NOT NULL) WITH (files='x.csv')",
            "CREATE TABLE s (a TEXT NOT NULL) WITH (files='y.csv')",
            "CREATE TABLE s (a TEXT NOT NULL) WITH (files='x.csv', date_order='mdy')",
            "CREATE TABLE s (a TEXT NOT NULL OPTIONS(matches='A')) WITH (files='x.csv')",
        ] {
            assert_ne!(
                target_hash(&base),
                target_hash(&t(changed)),
                "this change did not move the hash: {changed}"
            );
        }
    }

    #[test]
    fn resolving_globs_is_sorted_and_skips_tdy_files() {
        let dir = tempfile::TempDir::new().unwrap();
        for n in ["2025-02.csv", "2025-01.csv", "2024-12.csv", "notes.txt"] {
            std::fs::write(dir.path().join(n), "x").unwrap();
        }
        // The target, its lock and a sidecar must never become members.
        std::fs::write(dir.path().join("s.tdy.sql"), "x").unwrap();
        std::fs::write(dir.path().join("s.tdy.lock"), "x").unwrap();
        std::fs::write(dir.path().join("2025-01.csv.tdy.toml"), "x").unwrap();

        let target = t("CREATE TABLE s (a TEXT) WITH (files = '2025-*.csv, *.txt')");
        let got = resolve(&target, &dir.path().join("s.tdy.sql")).unwrap();
        assert_eq!(got, vec!["2025-01.csv", "2025-02.csv", "notes.txt"]);
    }

    #[test]
    fn exclude_removes_members() {
        let dir = tempfile::TempDir::new().unwrap();
        for n in ["2025-01.csv", "2025-02-entwurf.csv"] {
            std::fs::write(dir.path().join(n), "x").unwrap();
        }
        let target =
            t("CREATE TABLE s (a TEXT) WITH (files = '2025-*.csv', exclude = '*-entwurf.csv')");
        let got = resolve(&target, &dir.path().join("s.tdy.sql")).unwrap();
        assert_eq!(got, vec!["2025-01.csv"]);
    }

    #[test]
    fn expand_glob_matches_files_sorted_and_skips_companions() {
        let d = tempfile::tempdir().unwrap();
        // Pattern `a*` matches a.csv, a.csv.tdy.toml, and a.tdy.lock, but the latter
        // two should be filtered by the companion-skip logic since they end with
        // .tdy.toml or .tdy.lock.
        for n in ["b.csv", "a.csv", "a.csv.tdy.toml", "a.tdy.lock", "x.txt"] {
            std::fs::write(d.path().join(n), "").unwrap();
        }
        std::fs::create_dir(d.path().join("sub.csv")).unwrap(); // a dir, not a file
        let got = expand_glob(d.path(), "a*").unwrap();
        let names: Vec<String> =
            got.iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        assert_eq!(names, ["a.csv"]);
        assert!(got.iter().all(|p| p.starts_with(d.path())));
    }

    #[test]
    fn expand_glob_literal_passes_through_even_if_absent() {
        let d = tempfile::tempdir().unwrap();
        let got = expand_glob(d.path(), "missing.csv").unwrap();
        assert_eq!(got, vec![d.path().join("missing.csv")]);
        assert!(expand_glob(d.path(), "nothing-*.csv").unwrap().is_empty());
    }

    #[test]
    fn expand_glob_with_subdirectory() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("exports")).unwrap();
        std::fs::write(d.path().join("exports/2025-01.csv"), "").unwrap();
        let got = expand_glob(d.path(), "exports/2025-*.csv").unwrap();
        assert_eq!(got, vec![d.path().join("exports/2025-01.csv")]);
    }

    /// A declared reading changes what a member's values mean, so declaring,
    /// changing or retracting one voids the proofs.
    #[test]
    fn year_pivot_and_epoch_are_part_of_the_targets_meaning() {
        let parse = |s: &str| crate::target::Target::parse(s).unwrap();
        let hashes: Vec<String> = [
            "CREATE TABLE t (a DATE) WITH (files = '*.csv')",
            "CREATE TABLE t (a DATE OPTIONS(year_pivot = '30')) WITH (files = '*.csv')",
            "CREATE TABLE t (a DATE OPTIONS(year_pivot = '40')) WITH (files = '*.csv')",
            "CREATE TABLE t (a DATE OPTIONS(epoch = 'excel_days')) WITH (files = '*.csv')",
            "CREATE TABLE t (a DATE OPTIONS(epoch = 'seconds')) WITH (files = '*.csv')",
        ]
        .iter()
        .map(|s| target_hash(&parse(s)))
        .collect();
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    /// Where a column's value lives inside a JSON value is what the column
    /// means: declaring, moving or retracting a pointer voids the proofs.
    #[test]
    fn pointer_is_part_of_the_targets_meaning() {
        let hashes: Vec<String> = [
            "CREATE TABLE t (a TEXT OPTIONS(matches = 'games')) WITH (files = '*.json')",
            "CREATE TABLE t (a TEXT OPTIONS(matches = 'games', pointer = '/nh/x')) WITH (files = '*.json')",
            "CREATE TABLE t (a TEXT OPTIONS(matches = 'games', pointer = '/nl/x')) WITH (files = '*.json')",
        ]
        .iter()
        .map(|s| target_hash(&t(s)))
        .collect();
        assert_ne!(hashes[0], hashes[1]);
        assert_ne!(hashes[1], hashes[2]);
        assert_ne!(hashes[0], hashes[2]);
    }

    /// Declaring or retracting rounding changes what a member may do, so it
    /// voids the proofs, as `if_missing` does.
    #[test]
    fn round_is_part_of_the_targets_meaning() {
        let a = crate::target::Target::parse("CREATE TABLE t (a DECIMAL(14,2)) WITH (files = '*.csv')").unwrap();
        let b = crate::target::Target::parse(
            "CREATE TABLE t (a DECIMAL(14,2) OPTIONS(round = 'half_away')) WITH (files = '*.csv')",
        )
        .unwrap();
        assert_ne!(target_hash(&a), target_hash(&b));
    }

    /// A lock written by the published 0.2.0 must keep its proofs under a
    /// later build when the target declares none of the options added since.
    /// The literal is the `target_hash` that tdy 0.2.0 (built from the
    /// `v0.2.0` tag, release profile) wrote into `sales_ok.tdy.lock` after
    /// `tdy fit sales_ok.tdy.sql` on a scratch copy of
    /// `testdata/drifting_exports`, 2026-10-02. Before this was pinned,
    /// `round` and `provenance` were hashed even when absent, and every 0.2.0
    /// lock was refused as out of date.
    #[test]
    fn a_target_without_the_new_options_hashes_as_0_2_0_did() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/drifting_exports/sales_ok.tdy.sql");
        let target = Target::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(
            target_hash(&target),
            "b3:014431e4f12fe82b8b243fc42299e7c3bd405d9b0a0731589e4052823d4dc837"
        );
    }

    /// Hashed only when declared, but still a fact about *its* column: two
    /// targets that differ only in which column declares an option are two
    /// different datasets.
    #[test]
    fn a_declared_option_is_attributed_to_its_column() {
        let h = |a: &str, b: &str, with: &str| {
            target_hash(&t(&format!("CREATE TABLE t (a {a}, b {b}) WITH (files = '*.csv'{with})")))
        };
        let dec = "DECIMAL(14,2)";
        let on = "DECIMAL(14,2) OPTIONS(round = 'half_away')";
        assert_ne!(h(on, dec, ""), h(dec, on, ""), "round");
        let date = "DATE";
        let yp = "DATE OPTIONS(year_pivot = '30')";
        assert_ne!(h(yp, date, ""), h(date, yp, ""), "year_pivot");
        let ep = "DATE OPTIONS(epoch = 'seconds')";
        assert_ne!(h(ep, date, ""), h(date, ep, ""), "epoch");
        let text = "TEXT OPTIONS(matches = 'games')";
        let pt = "TEXT OPTIONS(matches = 'games', pointer = '/nh/x')";
        assert_ne!(h(pt, text, ""), h(text, pt, ""), "pointer");
        // And the table-level one moves the hash both ways.
        assert_ne!(h(date, date, ""), h(date, date, ", provenance = 'true'"), "provenance");
        assert_eq!(h(date, date, ""), h(date, date, ", provenance = 'false'"), "provenance off is absent");
        // Which sheet is read is which table is read.
        assert_ne!(h(date, date, ""), h(date, date, ", sheet = 'Q1'"), "sheet");
        assert_ne!(h(date, date, ", sheet = 'Q1'"), h(date, date, ", sheet = 'Q2'"), "sheet name");
    }

    fn plan() -> crate::spec::ParseSpec {
        use crate::spec::*;
        ParseSpec {
            extraction: Extraction::Json { lines: false, pointer: None, record: true },
            transforms: vec![],
            columns: vec![ColumnSpec {
                name: "price".into(),
                source: Some("games".into()),
                dtype: DType::Int64,
                nullable: true,
                parse: ValueParsing { na_values: vec!["".into(), "n/a".into()], ..Default::default() },
                pointer: Some("/nh/sellPrice/value".into()),
            }],
            confidence: Some(0.9),
            notes: vec!["`price` <- \"games\"".into()],
        }
    }

    /// A lock that holds no plan is exactly the lock tdy wrote before plans
    /// could live in one — version 1, byte for byte — so every existing lock
    /// and every target that does not opt in is untouched.
    #[test]
    fn a_lock_without_plans_is_version_1_byte_for_byte() {
        let mut a = m("2025-01.csv", None);
        a.spec_digest = "b3:s".into();
        let mut b = m("2025-03.csv", None);
        b.review = Some("why".into());
        b.accepted = true;
        let lock = Lock {
            lock_version: Lock::version_for(&[]),
            target: "t".into(),
            target_hash: "b3:t".into(),
            tool_version: "0".into(),
            created_at: "now".into(),
            specs: Vec::new(),
            members: vec![a, b],
        };
        assert_eq!(lock.lock_version, 1);
        let text = toml::to_string_pretty(&lock).unwrap();
        assert_eq!(
            text,
            "lock_version = 1\ntarget = \"t\"\ntarget_hash = \"b3:t\"\ntool_version = \"0\"\ncreated_at = \"now\"\n\n\
             [[member]]\npath = \"2025-01.csv\"\nblake3 = \"b3:x\"\nbytes = 1\nspec_digest = \"b3:s\"\n\n\
             [[member]]\npath = \"2025-03.csv\"\nblake3 = \"b3:x\"\nbytes = 1\nreview = \"why\"\naccepted = true\n"
        );
    }

    /// A lock holding plans: one `[[spec]]` entry per distinct plan, the
    /// ParseSpec laid out as a sidecar's `[spec]` table, each member naming
    /// its entry. It round-trips through the file, and anything a hand could
    /// break in it is refused by `load` with the file named.
    #[test]
    fn a_lock_with_a_spec_table_is_version_2_and_round_trips() {
        let d = tempfile::TempDir::new().unwrap();
        let t = d.path().join("items.tdy.sql");
        let id = crate::plans::spec_id(&plan(), crate::spec::InferenceMethod::Heuristic, None).unwrap();
        let entry = LockedSpec {
            id: id.clone(),
            method: crate::spec::InferenceMethod::Heuristic,
            tool_version: "0".into(),
            model: None,
            prompt_version: None,
            spec: plan(),
        };
        let mut a = m("acorn.json", None);
        a.spec = Some(id.clone());
        let mut b = m("zori.json", None);
        b.spec = Some(id.clone());
        b.notes = vec!["frame proved by elimination".into()];
        let specs = vec![entry];
        let lock = Lock {
            lock_version: Lock::version_for(&specs),
            target: "items".into(),
            target_hash: "b3:t".into(),
            tool_version: "0".into(),
            created_at: "now".into(),
            specs,
            members: vec![a, b],
        };
        assert_eq!(lock.lock_version, 2);
        lock.save(&t).unwrap();
        let text = std::fs::read_to_string(lock_path(&t)).unwrap();
        assert!(text.contains("lock_version = 2"), "{text}");
        assert!(text.contains("[[spec]]") && text.contains(&format!("id = \"{id}\"")), "{text}");
        assert!(text.contains("[spec.extraction]") && text.contains("[[spec.columns]]"), "laid out as a sidecar's [spec]:\n{text}");
        assert_eq!(text.matches(&format!("spec = \"{id}\"")).count(), 2, "{text}");
        assert_eq!(text.matches("notes = [").count(), 2, "the entry's notes and zori's own:\n{text}");

        let back = Lock::load(&t).unwrap().unwrap();
        assert_eq!(back.specs.len(), 1);
        assert_eq!(crate::plans::spec_id(&back.specs[0].spec, back.specs[0].method, None).unwrap(), id);
        assert_eq!(back.members[1].notes, vec!["frame proved by elimination".to_string()]);
        assert_eq!(back.members[0].spec.as_deref(), Some(id.as_str()));

        let refused = |body: String, want: &str| {
            std::fs::write(lock_path(&t), body).unwrap();
            let e = Lock::load(&t).expect_err(want);
            let msg = format!("{e:#}");
            assert!(msg.contains(want), "{want}: {msg}");
            assert!(msg.contains("items.tdy.lock"), "names the file: {msg}");
        };
        refused(text.replacen("bytes = 1\n", "bytes = 1\nsurprise = 1\n", 1), "surprise");
        refused(text.replacen(&format!("spec = \"{id}\""), "spec = \"b3:nothing\"", 1), "holds no such plan");
        refused(text.replace("format = \"json\"", "format = \"json\"\nlocale = \"de\""), "locale");
        refused(text.replace("lock_version = 2", "lock_version = 1"), "lock_version 1");
        refused(text.replace("lock_version = 2", "lock_version = 3"), "lock_version 3");
        refused(text.replacen("[[spec]]", "[[spec]]\nunknown = 1", 1), "unknown");
    }
}
