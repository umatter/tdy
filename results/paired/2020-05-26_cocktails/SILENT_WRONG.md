# A cell holding only a line break is read as NULL, and a trailing line break is removed — no note

Found in `all_drinks.csv` (2020-05-26). Whether this counts as a silent wrong value is for the
study's owner to rule on: it is tdy's fixed whitespace trim (`tdy schema`, ValueParsing: "trim ->
replace -> na check -> strip -> sign -> separators -> parse"), not a misparse. It is recorded here
because the raw file holds a value, tdy returns NULL (or a shorter string), nothing is refused,
reviewed or noted, and the published table differs by 123 rows because of it.

## Minimal reproduction (tdy 0.5.0, backend none)

```sh
printf 'id,measure\n1,"\n"\n2," cubes\n"\n3," "\n4,"1 oz "\n5,\n' > t.csv
cat > t.tdy.sql <<'SQL'
CREATE TABLE t (id BIGINT NOT NULL, measure TEXT) WITH (files = 't.csv', plans = 'lock');
SQL
tdy fit t.tdy.sql
tdy query "select id, measure, measure is null as is_null, length(measure) as len from dataset('t.tdy.sql')"
```

```
  t.csv                    fits      id<-"id"  measure<-"measure"
1 of 1 file(s) fit `t`.

+----+---------+---------+-----+
| id | measure | is_null | len |
+----+---------+---------+-----+
| 1  |         | true    |     |
| 2  | cubes   | false   | 5   |
| 3  |         | true    |     |
| 4  | 1 oz    | false   | 4   |
| 5  |         | true    |     |
+----+---------+---------+-----+
```

Row 1's cell is `"\n"` and row 3's is `" "`: both come back NULL on a TEXT column, the same as the
truly empty row 5. Row 2's `" cubes\n"` comes back `cubes`. `messy('t.csv')` gives the same table.
`tdy profile` counts the column as 2 non-empty, 3 empty. No note in `fit`, the sidecar or the lock.

## In the case

`raw/measures/all_drinks.csv`: 123 `strMeasureN` cells are `"\n"` beside a filled `strIngredientN`
(first: row_id 8, slot 6, ingredient `Coca-Cola`). The published `cocktails.csv` keeps those rows
with `measure` = `"\n"` (readr evidently leaves line breaks); tdy's `measure` is NULL, and the table's
own rule "keep rows where ingredient and measure are present" drops them: 1981 rows instead of 2104.
31 further cells differ by a trailing `\n` or `\r\n` (`"cubes\n"` vs `cubes`).

The README says a TEXT column "reads no missing-value vocabulary of its own"; it does not say that
whitespace-only cells are NULL or that TEXT values are trimmed. Nothing in the target or the
sidecar turns the trim off.
