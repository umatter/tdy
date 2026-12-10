//! `OPTIONS(na_values = '…')`: a target column declares what its sources
//! write for "no value".
//!
//! Which token stands for a missing value is a convention of whoever made
//! the file (`.....` in one statistics office's tables, `x` in another's),
//! and no cell states it — so the planner never guesses one. Undeclared, such
//! a cell is a value that does not type and the member is refused; declared,
//! it is a NULL, with a note and no review, and the declaration is enforced
//! against every member's spec.

use std::path::{Path, PathBuf};

use tdy::config::Limits;
use tdy::conform::conforms;
use tdy::fit::{fit, FitError, Gap};
use tdy::target::Target;

fn tdy_in(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_tdy"))
        .args(args)
        .current_dir(dir)
        .env("TDY_BACKEND", "none")
        .output()
        .expect("run tdy");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

/// One file and one target in a scratch directory.
fn pair(csv: &str, sql: &str) -> (tempfile::TempDir, PathBuf, Target) {
    let d = tempfile::TempDir::new().unwrap();
    let f = d.path().join("m.csv");
    std::fs::write(&f, csv).unwrap();
    std::fs::write(d.path().join("t.tdy.sql"), sql).unwrap();
    let t = Target::parse(sql).unwrap_or_else(|e| panic!("target must parse: {e:#}"));
    (d, f, t)
}

/// Ages per canton, with `.....` where the office had no figure and `x`
/// where it withheld one. 3 ages, 126; 2 places, both of the cantons that
/// have a figure for neither.
const AGES: &str = "Kanton;Alter;Ort\nBern;41;Thun\nUri;.....;x\nZug;43;Baar\nGlarus;X;x\nJura;42;Pruntrut\n";

fn ages(options: &str, ort: &str) -> String {
    format!(
        "CREATE TABLE t (kanton TEXT NOT NULL, alter_ BIGINT OPTIONS(matches = 'Alter'{options}), \
         ort TEXT{ort}) WITH (files = 'm.csv');"
    )
}

/// Undeclared, the token is a value that is not a number: a gap naming the
/// column, never a NULL the planner made up.
#[test]
fn an_undeclared_token_is_a_gap() {
    let (_d, f, t) = pair(AGES, &ages("", ""));
    let gaps = match fit(&f, &t, Limits::default()) {
        Err(FitError::Gaps(g)) => g,
        other => panic!("expected gaps, got {:?}", other.map(|f| f.notes)),
    };
    // `.....` holds no digit and no letter, and reading it as NULL would
    // make the column type, so the gap names the declaration. `X` is a
    // letter: nothing suggests it, and with it in the column the hint that
    // `.....` alone would cure is not given.
    let why = |g: &[Gap]| {
        g.iter()
            .find_map(|g| match g {
                Gap::Untypable { column, why, .. } if column == "alter_" => Some(why.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no gap for alter_: {g:?}"))
    };
    assert!(!why(&gaps).contains("na_values"), "{}", why(&gaps));

    let (_d, f, t) = pair("Kanton;Alter\nBern;41\nUri;.....\nZug;43\n", &ages("", "").replace(", ort TEXT", ""));
    let gaps = match fit(&f, &t, Limits::default()) {
        Err(FitError::Gaps(g)) => g,
        other => panic!("expected gaps, got {:?}", other.map(|f| f.notes)),
    };
    assert!(
        why(&gaps).contains(
            "\".....\" holds no digit and no letter; if that is how this source writes \"no value\", \
             declare it by adding `na_values = '.....'` to the OPTIONS of `alter_`"
        ),
        "{}",
        why(&gaps)
    );

    // A NOT NULL column is never told to declare a NULL.
    let sql = "CREATE TABLE t (kanton TEXT NOT NULL, alter_ BIGINT NOT NULL OPTIONS(matches = 'Alter')) WITH (files = 'm.csv');";
    let (_d, f, t) = pair("Kanton;Alter\nBern;41\nUri;.....\nZug;43\n", sql);
    let gaps = match fit(&f, &t, Limits::default()) {
        Err(FitError::Gaps(g)) => g,
        other => panic!("expected gaps, got {:?}", other.map(|f| f.notes)),
    };
    assert!(!why(&gaps).contains("na_values"), "{}", why(&gaps));
}

/// Declared, each listed token is a NULL — in whatever case the file writes
/// it — and the plan says so, with no review.
#[test]
fn a_declared_token_is_read_as_null() {
    let (d, f, t) = pair(AGES, &ages(", na_values = '....., x'", ""));
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
    assert!(
        fitted.notes.iter().any(|n| n == "`alter_`: \".....\", \"x\" read as NULL, as the target declares (na_values)"),
        "{:?}",
        fitted.notes
    );
    assert!(conforms(&fitted.spec, &t).is_ok());

    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    assert!(!text.contains("REVIEW"), "{text}");
    let (ok, text) = tdy_in(
        d.path(),
        &["query", "SELECT count(*) AS n, count(alter_) AS a, sum(alter_) AS s, count(ort) AS o FROM dataset('t.tdy.sql')"],
    );
    assert!(ok, "{text}");
    // The text column declares nothing, so its `x` stays a value.
    assert!(text.contains("| 5 | 3 | 126 | 5 |"), "{text}");
}

/// A text column reads no missing-value vocabulary of its own ("NA" is
/// Namibia), so a declared token is the only one it nulls.
#[test]
fn a_text_column_nulls_only_what_is_declared() {
    let (d, _f, _t) = pair(AGES, &ages(", na_values = '....., x'", " OPTIONS(na_values = 'x')"));
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(
        d.path(),
        &["query", "SELECT count(*) AS n, count(ort) AS o FROM dataset('t.tdy.sql')"],
    );
    assert!(ok, "{text}");
    assert!(text.contains("| 5 | 3 |"), "{text}");
}

/// Under a declared wide reading the option sits on the value column, whose
/// cells are the ones that hold the token.
#[test]
fn the_value_column_of_a_wide_member_takes_it() {
    let sql = "CREATE TABLE t (kanton TEXT NOT NULL OPTIONS(matches = 'Kanton'), \
               jahr BIGINT NOT NULL OPTIONS(from = 'header'), \
               wert DECIMAL(10,1) OPTIONS(from = 'cells', na_values = '.....')) WITH (files = 'm.csv');";
    let csv = "Kanton;2021;2022\nBern;1.5;2.5\nUri;.....;3.0\n";
    let (d, f, t) = pair(csv, sql);
    let fitted = fit(&f, &t, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(fitted.review.is_none(), "{:?}", fitted.review);
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(
        d.path(),
        &["query", "SELECT count(*) AS n, count(wert) AS w, sum(wert) AS s FROM dataset('t.tdy.sql')"],
    );
    assert!(ok, "{text}");
    assert!(text.contains("| 4 | 3 | 7.0 |"), "{text}");

    // Without it, the same member is refused for that cell.
    let (_d, f, t) = pair(csv, &sql.replace(", na_values = '.....'", ""));
    assert!(matches!(fit(&f, &t, Limits::default()), Err(FitError::Gaps(_))));
}

/// What a target may not say with it.
#[test]
fn the_target_refuses_a_declaration_it_could_not_keep() {
    for (column, why) in [
        ("a BIGINT NOT NULL OPTIONS(na_values = 'x')", "na_values on a NOT NULL column is a contradiction"),
        ("a BIGINT OPTIONS(na_values = '')", "lists nothing"),
        ("a BIGINT OPTIONS(na_values = ' , ')", "lists nothing"),
        (
            "a BIGINT OPTIONS(from = 'header', na_values = 'x'), b BIGINT OPTIONS(from = 'cells')",
            "na_values cannot be declared on the from = 'header' column",
        ),
    ] {
        let sql = format!("CREATE TABLE t ({column}) WITH (files = '*.csv')");
        let e = Target::parse(&sql).expect_err(&sql);
        assert!(format!("{e:#}").contains(why), "{sql}: {e:#}");
    }
    let t = Target::parse("CREATE TABLE t (a BIGINT OPTIONS(na_values = '....., x', na_values = 'k.A.')) WITH (files = '*.csv')")
        .unwrap();
    assert_eq!(t.columns[0].na_values, [".....", "x", "k.A."]);
}

/// A declared token changes what a cell means, so it voids the proofs; a
/// target declaring none hashes as it always did (pinned in `lockfile`).
#[test]
fn the_declaration_is_part_of_the_target_hash() {
    let h = |options: &str| {
        tdy::lockfile::target_hash(
            &Target::parse(&format!("CREATE TABLE t (a BIGINT{options}, b TEXT) WITH (files = '*.csv')")).unwrap(),
        )
    };
    assert_ne!(h(""), h(" OPTIONS(na_values = 'x')"));
    assert_ne!(h(" OPTIONS(na_values = 'x')"), h(" OPTIONS(na_values = 'y')"));
    assert_ne!(h(" OPTIONS(na_values = 'x, y')"), h(" OPTIONS(na_values = 'xy')"));
    // On which column it is declared is part of it.
    let moved = tdy::lockfile::target_hash(
        &Target::parse("CREATE TABLE t (a BIGINT, b TEXT OPTIONS(na_values = 'x')) WITH (files = '*.csv')").unwrap(),
    );
    assert_ne!(h(" OPTIONS(na_values = 'x')"), moved);
}

/// The declaration is enforced: a spec that reads the column without a
/// declared token contradicts the target — which is also what makes tdy's
/// own plans re-plan when a token is added.
#[test]
fn a_spec_that_lacks_a_declared_token_does_not_conform() {
    let (d, f, declared) = pair(AGES, &ages(", na_values = '....., x'", " OPTIONS(na_values = 'x')"));
    // A plan made under a target that declares the token for `alter_` only.
    let narrower = Target::parse(&ages(", na_values = '....., x'", "")).unwrap();
    let fitted = fit(&f, &narrower, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let mismatches = conforms(&fitted.spec, &declared).expect_err("`ort` reads x as a value");
    let text: Vec<String> = mismatches.iter().map(|m| m.message()).collect();
    assert!(
        text.iter().any(|m| m.contains("`ort`: the target declares na_values the spec does not read as NULL (\"x\")")),
        "{text:?}"
    );

    // In a pile: fit under the narrower target, then declare the token. The
    // member's own plan is re-planned, and `ort` loses its two `x`.
    std::fs::write(d.path().join("t.tdy.sql"), ages(", na_values = '....., x'", "")).unwrap();
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    std::fs::write(d.path().join("t.tdy.sql"), ages(", na_values = '....., x'", " OPTIONS(na_values = 'x')")).unwrap();
    let (ok, text) = tdy_in(d.path(), &["query", "SELECT count(ort) AS o FROM dataset('t.tdy.sql')"]);
    assert!(!ok, "a changed declaration is drift: {text}");
    let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
    assert!(ok, "{text}");
    let (ok, text) = tdy_in(d.path(), &["query", "SELECT count(ort) AS o FROM dataset('t.tdy.sql')"]);
    assert!(ok, "{text}");
    assert!(text.contains("| 3 |"), "{text}");
}

/// Retracting the declaration takes the reading with it. The plan made
/// under it still conforms — a spec may null more than a target lists — so
/// tdy re-plans its own, and the file is the gap it was before; under
/// `plans = 'lock'` as with sidecars.
#[test]
fn a_retracted_token_is_no_longer_read_as_null() {
    for plans in ["", ", plans = 'lock'"] {
        let csv = "Kanton;Alter\nBern;41\nUri;.....\nZug;43\n";
        let sql = |na: &str| {
            format!(
                "CREATE TABLE t (kanton TEXT NOT NULL, alter_ BIGINT OPTIONS(matches = 'Alter'{na})) \
                 WITH (files = 'm.csv'{plans});"
            )
        };
        let (d, _f, _t) = pair(csv, &sql(", na_values = '.....'"));
        let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok, "{plans}: {text}");
        // Unchanged, the plan is reused.
        let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && text.contains("existing spec"), "{plans}: {text}");

        std::fs::write(d.path().join("t.tdy.sql"), sql("")).unwrap();
        let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(!ok, "{plans}: {text}");
        assert!(text.contains("GAP") && text.contains("cannot parse \".....\""), "{plans}: {text}");
    }
}

/// The same retraction on a TEXT column, with a token the built-in
/// vocabulary holds. A text column reads none of that vocabulary — "NA" is
/// Namibia — so the token was there by declaration only; the first cut of
/// the retraction check counted it as built-in, reused the plan ("fits
/// (existing spec)") and kept serving NULL where the file says `NA`. Found
/// by the paired study's second wave.
#[test]
fn a_retracted_vocabulary_token_on_a_text_column_is_read_again() {
    for plans in ["", ", plans = 'lock'"] {
        let csv = "country,code\nNamibia,NA\nBern,BE\n";
        let sql = |na: &str| format!("CREATE TABLE t (country TEXT, code TEXT{na}) WITH (files = 'm.csv'{plans});");
        let q = "SELECT country, code IS NULL AS missing FROM dataset('t.tdy.sql')";
        let (d, _f, _t) = pair(csv, &sql(" OPTIONS(na_values = 'NA')"));
        let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok, "{plans}: {text}");
        let (ok, text) = tdy_in(d.path(), &["query", q, "--format", "csv"]);
        assert!(ok && text.contains("Namibia,true"), "{plans}: {text}");
        // Unchanged, the plan is reused.
        let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && text.contains("existing spec"), "{plans}: {text}");

        std::fs::write(d.path().join("t.tdy.sql"), sql("")).unwrap();
        let (ok, text) = tdy_in(d.path(), &["fit", "t.tdy.sql"]);
        assert!(ok && !text.contains("existing spec"), "{plans}: {text}");
        let (ok, text) = tdy_in(d.path(), &["query", q, "--format", "csv"]);
        assert!(ok && text.contains("Namibia,false"), "{plans}: {text}");
    }
}
