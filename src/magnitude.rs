//! Is one member's money in a different unit from the pile's?
//!
//! The Rappen class: a month exported in cents beside eleven in francs
//! parses, type-checks and binds, and its total is a hundred times what it
//! should be with the error invisible in any single row. Nothing about the
//! bytes says so. What does say so is the *pile*: a member whose typical
//! value is ten times the others' is worth a person's look before it joins.
//!
//! Medians, not totals — a partial final month has a small total and an
//! ordinary median — and a threshold of ten, which catches a factor of a
//! hundred with room to spare and lets an ordinary busy month through. This
//! is a review reason, never a refusal: the number is put in front of a
//! person, and `--accept` records that they looked.

use std::collections::HashMap;

/// One member's typical absolute value per numeric column.
pub type Medians = HashMap<String, f64>;

/// What one member gives the check: a typical value for every numeric column
/// with enough values in it, and the count of every one with too few.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    pub medians: Medians,
    /// Columns with at least one value but fewer than [`MIN_ROWS`].
    pub short: HashMap<String, usize>,
}

/// How every note about a member the check could not judge begins, so the
/// CLI can show it: an abstention said out loud is not a silent one.
pub const UNCHECKED_PREFIX: &str = "unit not checked: ";

/// A member and column the check had to leave alone, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Unchecked {
    /// Index into the members handed to [`unchecked`].
    pub member: usize,
    pub column: String,
    pub why: Why,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// The member has this many values in the column, fewer than [`MIN_ROWS`].
    FewValues(usize),
    /// Only this many members have a typical value for the column, fewer
    /// than [`MIN_MEMBERS`].
    FewMembers(usize),
}

/// A member whose typical value is out of scale with the pile's.
#[derive(Debug, Clone, PartialEq)]
pub struct Outlier {
    /// Index into the members handed to [`outliers`].
    pub member: usize,
    pub column: String,
    pub median: f64,
    pub pile_median: f64,
    /// `median / pile_median`, or its reciprocal when below one.
    pub ratio: f64,
}

/// The factor at which a member's typical value is a different unit rather
/// than a busy month: a hundred is the Rappen class, ten leaves room.
pub const THRESHOLD: f64 = 10.0;

/// Fewer members than this and no member can be called the odd one out.
pub const MIN_MEMBERS: usize = 3;

/// A member contributes a typical value for a column only with at least this
/// many non-null values in it. The median of fewer is a value, not a typical
/// one: a one-row file's "median" is that row, and a pile of small files
/// differs by ordinary variation, not by unit.
pub const MIN_ROWS: usize = 5;

impl Outlier {
    /// The review reason: what was measured, against what, and the question
    /// a person has to answer.
    pub fn reason(&self) -> String {
        format!(
            "`{}`: this member's typical value (median {}) is {}×{} the pile's (median {}) — a \
             different unit? Accept only if these really are the same unit as the other members'",
            self.column,
            fmt(self.median),
            fmt(self.ratio),
            // The ratio is the reciprocal when the member is the smaller one;
            // "54 is 12.14× 655.5" read as a claim the numbers contradict.
            if self.median < self.pile_median { " below" } else { "" },
            fmt(self.pile_median)
        )
    }
}

/// A number the way a person would write it in a sentence: no trailing
/// zeros, at most two decimals.
fn fmt(x: f64) -> String {
    let s = format!("{x:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".to_string() } else { s.to_string() }
}

impl Unchecked {
    /// The note under the member: which column, what was missing, and what
    /// the check would have needed.
    pub fn note(&self) -> String {
        match self.why {
            Why::FewValues(n) => format!(
                "{UNCHECKED_PREFIX}`{}` has {n} value{} here; comparing its unit with the pile's takes {MIN_ROWS}",
                self.column,
                if n == 1 { "" } else { "s" }
            ),
            Why::FewMembers(n) => format!(
                "{UNCHECKED_PREFIX}`{}` has a typical value in only {n} members; telling which one is in \
                 another unit takes {MIN_MEMBERS}",
                self.column
            ),
        }
    }
}

/// The median absolute value of every numeric column of a typed batch,
/// nulls ignored. A column with fewer than [`MIN_ROWS`] values has no typical
/// value and is absent.
pub fn medians(batch: &datafusion::arrow::record_batch::RecordBatch) -> Medians {
    profile(batch).medians
}

/// A member's [`Profile`]: its typical values, and the numeric columns that
/// hold some values but too few to have one.
pub fn profile(batch: &datafusion::arrow::record_batch::RecordBatch) -> Profile {
    use datafusion::arrow::array::{Array, Decimal128Array, Float64Array, Int64Array};
    use datafusion::arrow::datatypes::DataType;
    let mut out = Profile::default();
    for (i, field) in batch.schema().fields().iter().enumerate() {
        let col = batch.column(i);
        let mut vals: Vec<f64> = match field.data_type() {
            DataType::Int64 => {
                let a = col.as_any().downcast_ref::<Int64Array>().expect("Int64");
                (0..a.len()).filter(|&j| !a.is_null(j)).map(|j| (a.value(j) as f64).abs()).collect()
            }
            DataType::Float64 => {
                let a = col.as_any().downcast_ref::<Float64Array>().expect("Float64");
                (0..a.len()).filter(|&j| !a.is_null(j) && a.value(j).is_finite()).map(|j| a.value(j).abs()).collect()
            }
            DataType::Decimal128(_, scale) => {
                let a = col.as_any().downcast_ref::<Decimal128Array>().expect("Decimal128");
                let div = 10f64.powi(i32::from(*scale));
                (0..a.len()).filter(|&j| !a.is_null(j)).map(|j| (a.value(j) as f64 / div).abs()).collect()
            }
            _ => continue,
        };
        if vals.len() < MIN_ROWS {
            if !vals.is_empty() {
                out.short.insert(field.name().to_string(), vals.len());
            }
            continue;
        }
        if let Some(m) = median(&mut vals) {
            out.medians.insert(field.name().to_string(), m);
        }
    }
    out
}

/// Every member and column [`outliers`] cannot judge, in member then column
/// order: a column the member holds too few values in, and a column too few
/// members have a typical value for. A column a member holds no value in is
/// nothing that could be in the wrong unit, and is not named.
pub fn unchecked(members: &[Profile]) -> Vec<Unchecked> {
    let mut carrying: HashMap<&str, usize> = HashMap::new();
    for m in members {
        for column in m.medians.keys() {
            *carrying.entry(column.as_str()).or_default() += 1;
        }
    }
    let mut out = Vec::new();
    for (member, m) in members.iter().enumerate() {
        let mut found: Vec<(String, Why)> =
            m.short.iter().map(|(c, n)| (c.clone(), Why::FewValues(*n))).collect();
        for column in m.medians.keys() {
            let n = carrying[column.as_str()];
            if n < MIN_MEMBERS {
                found.push((column.clone(), Why::FewMembers(n)));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        out.extend(found.into_iter().map(|(column, why)| Unchecked { member, column, why }));
    }
    out
}

fn median(vals: &mut [f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = vals.len();
    Some(if n % 2 == 1 { vals[n / 2] } else { (vals[n / 2 - 1] + vals[n / 2]) / 2.0 })
}

/// Which members are out of scale with the pile, per column. The pile's
/// reference for a column is the median of the members' medians; a member
/// whose median is `threshold`× above or below it is an outlier. Needs at
/// least [`MIN_MEMBERS`] members carrying the column — with two, neither is
/// the odd one out. A column whose reference is zero is not judged.
pub fn outliers(members: &[Medians], threshold: f64) -> Vec<Outlier> {
    let mut columns: Vec<&String> = members.iter().flat_map(|m| m.keys()).collect();
    columns.sort();
    columns.dedup();
    let mut out = Vec::new();
    for column in columns {
        let mut present: Vec<(usize, f64)> =
            members.iter().enumerate().filter_map(|(i, m)| m.get(column).map(|v| (i, *v))).collect();
        if present.len() < MIN_MEMBERS {
            continue;
        }
        let mut vals: Vec<f64> = present.iter().map(|(_, v)| *v).collect();
        let Some(pile) = median(&mut vals) else { continue };
        if pile <= 0.0 {
            continue;
        }
        present.sort_by_key(|(i, _)| *i);
        for (i, v) in present {
            let ratio = if v >= pile { v / pile } else { pile / v };
            if ratio.is_finite() && ratio >= threshold {
                out.push(Outlier { member: i, column: column.clone(), median: v, pile_median: pile, ratio });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn m(pairs: &[(&str, f64)]) -> Medians {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    /// A member below the pile is said to be below it: the ratio is a
    /// reciprocal there, and "54 is 12.14× 655.5" contradicted itself.
    #[test]
    fn the_reason_says_which_way_the_member_is_off() {
        let low = vec![m(&[("n", 54.0)]), m(&[("n", 655.5)]), m(&[("n", 700.0)])];
        let r = outliers(&low, 10.0)[0].reason();
        assert!(r.contains("(median 54) is 12.14× below the pile's (median 655.5)"), "{r}");
        let high = vec![m(&[("n", 1100.0)]), m(&[("n", 1200.0)]), m(&[("n", 115000.0)])];
        let r = outliers(&high, 10.0)[0].reason();
        assert!(r.contains("× the pile's") && !r.contains("below"), "{r}");
    }

    #[test]
    fn a_member_a_hundred_times_the_pile_is_an_outlier_either_way() {
        let members = vec![m(&[("amount", 1100.0)]), m(&[("amount", 1200.0)]), m(&[("amount", 115000.0)])];
        let out = outliers(&members, 10.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].member, 2);
        assert_eq!(out[0].column, "amount");
        assert!((out[0].ratio - 115000.0 / 1200.0).abs() < 1e-9, "{}", out[0].ratio);

        let members = vec![m(&[("amount", 1100.0)]), m(&[("amount", 12.0)]), m(&[("amount", 1200.0)])];
        let out = outliers(&members, 10.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].member, 1);
        assert!(out[0].ratio > 90.0, "a member a hundred times *smaller* is the same question");
    }

    /// A busy month is not a different unit.
    #[test]
    fn nine_times_is_not_an_outlier_and_a_pile_of_two_is_not_judged() {
        let members = vec![m(&[("amount", 100.0)]), m(&[("amount", 110.0)]), m(&[("amount", 950.0)])];
        assert!(outliers(&members, 10.0).is_empty());
        let members = vec![m(&[("amount", 100.0)]), m(&[("amount", 100000.0)])];
        assert!(outliers(&members, 10.0).is_empty(), "with two members, which one is wrong?");
    }

    /// A column a member lacks a median for (all null, or absent) is skipped
    /// for that member and does not move the pile's reference.
    #[test]
    fn a_missing_median_is_skipped() {
        let members = vec![m(&[("amount", 100.0)]), m(&[]), m(&[("amount", 100.0)]), m(&[("amount", 10000.0)])];
        let out = outliers(&members, 10.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].member, 3);
    }

    fn int_batch(vals: Vec<Option<i64>>) -> datafusion::arrow::record_batch::RecordBatch {
        use datafusion::arrow::array::Int64Array;
        use datafusion::arrow::datatypes::{DataType, Field, Schema};
        let schema = Arc::new(Schema::new(vec![Field::new("amount", DataType::Int64, true)]));
        datafusion::arrow::record_batch::RecordBatch::try_new(schema, vec![Arc::new(Int64Array::from(vals))]).unwrap()
    }

    #[test]
    fn a_member_needs_five_values_to_have_a_typical_one() {
        let four = int_batch(vec![Some(1), Some(2), Some(3), Some(4)]);
        assert!(medians(&four).is_empty(), "the median of four is a value, not a typical one");
        // Nulls are not values: five rows with one null is four.
        let nulled = int_batch(vec![Some(1), Some(2), None, Some(4), Some(5)]);
        assert!(medians(&nulled).is_empty());
        let five = int_batch(vec![Some(1), Some(2), Some(3), Some(4), Some(5)]);
        assert_eq!(medians(&five).get("amount"), Some(&3.0));
    }

    /// A member under the floor has no median, so it is neither judged nor
    /// counted: the same three members flag at five rows and not at four.
    #[test]
    fn a_member_under_the_floor_is_not_flagged_and_one_at_it_is() {
        let scaled = |n: usize| {
            let rows = |v: i64| int_batch(vec![Some(v); n]);
            vec![medians(&rows(100)), medians(&rows(100)), medians(&rows(10_000))]
        };
        assert!(outliers(&scaled(MIN_ROWS - 1), 10.0).is_empty());
        let out = outliers(&scaled(MIN_ROWS), 10.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].member, 2);
        // And the small member does not count toward MIN_MEMBERS either.
        let mixed = vec![
            medians(&int_batch(vec![Some(100); 5])),
            medians(&int_batch(vec![Some(100); 5])),
            medians(&int_batch(vec![Some(100_000); 4])),
        ];
        assert!(outliers(&mixed, 10.0).is_empty(), "two contributing members judge nothing");
    }

    /// The check abstains in two ways and says which: a member with too few
    /// values has no typical one, and a column too few members carry has no
    /// odd one out. A column a member holds no value in is nothing to check.
    #[test]
    fn a_member_the_check_cannot_judge_is_named_with_the_reason() {
        let rows = |v: i64, n: usize| profile(&int_batch(vec![Some(v); n]));
        let un = unchecked(&[rows(100, 5), rows(100, 5), rows(100, 5), rows(10_000, 4)]);
        assert_eq!(un.len(), 1, "{un:?}");
        assert_eq!((un[0].member, un[0].column.as_str()), (3, "amount"));
        let note = un[0].note();
        assert!(note.starts_with(UNCHECKED_PREFIX) && note.contains("`amount` has 4 values here"), "{note}");

        // Without the short member only two have a typical value, so the
        // check judges nothing and all three say why.
        let un = unchecked(&[rows(100, 5), rows(100, 5), rows(10_000, 4)]);
        let whys: Vec<_> = un.iter().map(|u| (u.member, u.why.clone())).collect();
        assert_eq!(whys, vec![(0, Why::FewMembers(2)), (1, Why::FewMembers(2)), (2, Why::FewValues(4))]);

        let un = unchecked(&[rows(100, 5), rows(10_000, 5)]);
        assert_eq!(un.iter().map(|u| u.member).collect::<Vec<_>>(), vec![0, 1], "with two, neither is judged");
        assert!(un[0].note().contains("in only 2 members"), "{}", un[0].note());

        assert!(unchecked(&[rows(100, 5), rows(100, 5), rows(100, 5)]).is_empty());
        let empty = profile(&int_batch(vec![None; 3]));
        assert!(unchecked(&[rows(100, 5), rows(100, 5), rows(100, 5), empty]).is_empty());
    }

    #[test]
    fn the_reason_names_the_column_the_medians_and_the_factor() {
        let o = Outlier { member: 2, column: "amount".into(), median: 115000.0, pile_median: 1150.0, ratio: 100.0 };
        let r = o.reason();
        assert!(r.contains("`amount`") && r.contains("115000") && r.contains("1150") && r.contains("100"), "{r}");
        assert!(r.to_lowercase().contains("unit"), "{r}");
    }
}
