# 2019-01-22 incarceration — log

Script `example_code.R` reads `incarceration_trends.csv` from a URL; the file of that name in the
week folder has the columns the script selects (`yfips … land_area`, `total_pop_15to64 …
white_pop_15to64`, `total_prison_pop … white_prison_pop`, `total_jail_pretrial …
male_jail_pretrial`; 147,533 rows, 79 columns, `yfips` unique), so it is the raw file. One raw file
feeds all four tables:

- `prison_population.csv`: the nine `*_pop_15to64` columns made long (pop_category, population),
  left-joined to the nine `*_prison_pop` columns made long.
- `pretrial_population.csv`: the same population, left-joined to the three `*_jail_pretrial` columns.
- `prison_summary.csv`, `pretrial_summary.csv`: complete rows only, per year × urbanicity ×
  pop_category, `sum(x) / sum(population) * 100000`.

Three targets on the one file, each a wide reading (`series` from the header, TEXT key with `keys`
listed; the cells DOUBLE), `plans = 'lock'`: `population`, `prison_pop`, `pretrial`. SQL joins on
`yfips` and the group, recodes the header name to the published label, aggregates.
All commands `tdy --backend none …`, in this folder.

## Attempt 1 — all three targets fit, no review

```
raw/incarceration_trends.csv fits      yfips<-"yfips"  year<-"year"  state<-"state"  county_name<-"county_name"  urbanicity<-"urbanicity"  region<-"region"  division<-"division"  series<-the header of 9 columns  population<-the cells of 9 columns
1 of 1 file(s) fit `population`.
```
(fit 5.6–6.5 s, 83 MB peak each; each query 5.6–7.3 s, 250–550 MB peak.)

Compare, every row (key: year, state, county_name, pop_category — unique on both sides):

- `pretrial_population`: 1,327,797 rows both sides, equal key sets, 0 different (4 cells close:
  published `4.8422789999999996`, raw text and tdy `4.842279`).
- `prison_population`: equal key sets; 35,643 `prison_population` cells differ, all published `NA`
  against a tdy value.
- `prison_summary`: 884 of 1000 differ. `pretrial_summary`: 186 of 552 differ.

### The 35,643 cells — published_wrong

Checked against the raw file for every one of them: the raw cell is a non-integer (first: 1984 IL
Adams County, `black_prison_pop` = `18.8`), tdy's value equals the raw value, and the published
cell is `NA`. The raw file has exactly 35,643 non-integer `*_prison_pop` cells and the published
table has `NA` at every one; the published column holds no non-integer at all. (Consistent with
the column having been typed integer when the script read it; the script is not on trial here.)

### The summaries — the published rule is not the script's

A Python pass over the *published* `*_population.csv` with the script's rule (drop rows with any
NA, group, divide) agrees with the published summaries on only 668/1000 and 366/552 cells, so the
published summaries were not made from the published long tables by the script on disk. Over the
raw file, requiring `commuting_zone`, `metro_area` and `land_area` to be present as well gives
552/552 for pretrial (414 with commuting_zone alone, 504 with metro_area alone, 366 with
land_area alone): the summary dropped incomplete rows before those three columns were removed.

## Attempt 2 — the published summary rule

`population.tdy.sql` gains `commuting_zone BIGINT`, `metro_area BIGINT`, `land_area DOUBLE`
(refit: fits, no review); both summary queries require them `IS NOT NULL`. The two long tables are
unchanged.

- `pretrial_summary`: 552 rows, equal key sets, 382 exact, 170 close (1e-9), 0 different.
- `prison_summary`: 1000 rows, equal key sets, 198 exact, 802 different — tdy sums the 35,643
  values the published input had lost. Check, not delivered: the same query with
  `AND prison_population = floor(prison_population)` added (i.e. dropping exactly those cells)
  gives 1000 of 1000 exact against the published file. So all 802 follow from the published
  `NA`s; the raw file supports tdy.

## Outcomes

| table | outcome | rows pub / tdy | different |
|---|---|---|---|
| prison_population | IDENTICAL_BUT_FOR_SOURCE | 1,327,797 / 1,327,797 | 35,643 (published_wrong) |
| pretrial_population | IDENTICAL | 1,327,797 / 1,327,797 | 0 |
| prison_summary | IDENTICAL_BUT_FOR_SOURCE | 1000 / 1000 | 802 (published_wrong, derived) |
| pretrial_summary | IDENTICAL | 552 / 552 | 0 |
