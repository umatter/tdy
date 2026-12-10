# 2020-05-26 cocktails — log

Script `clean_cocktails.R`:
- `all_drinks.csv` -> `cocktails.csv`: the 15 `strIngredientN` columns made long, the 15
  `strMeasureN` columns made long, joined on drink and slot number, rows kept where both are present.
- `mr-boston-flattened.csv` -> `boston_cocktails.csv`: the same over 6 `ingredient-N` /
  `measurement-N` columns, with `row_id` = the recipe's position in the file.

A target declares one wide pair (`from = 'header'` / `from = 'cells'`), so each table takes two
targets (ingredients, measures) joined in SQL. All commands `tdy --backend none …`, in this folder.

## cocktails.csv

### Attempt 1 — fits, with a REVIEW that must not be accepted

`drink_ingredients.tdy.sql`, `drink_measures.tdy.sql` over `raw/all_drinks.csv` (first column has
an empty header: bound as `matches = 'col_1'`; TEXT key, so `keys` lists the 15 header cells).

```
raw/all_drinks.csv       REVIEW    row_id<-"col_1"  drink<-"strDrink"  id_drink<-"idDrink"  slot<-the header of 15 columns  measure<-the cells of 15 columns
    note: a run of 339 line(s) at lines 787–1125 was not read
    REVIEW: a run of 339 line(s) at lines 787–1125 was not read — accept only if those lines are not part of this dataset
    Accept:  tdy fit drink_measures.tdy.sql --accept raw/all_drinks.csv
```

Lines 787–1125 are data. Record 391 (Old Fashioned) has a quoted `strInstructions` cell holding
`…whiskey.\r\n\r\nGarnish…`; physical line 786 is that blank line inside the quotes. The blank-row
split takes it for a table boundary, keeps lines 1–786 (which end inside the open quote) and drops
the rest. Not accepted. (In a scratch copy, accepted: `count(distinct row_id)` = 392 of 546 drinks.
`messy('all_drinks.csv')` on a scratch copy reads all 546.)

### Attempt 2 — single-file fit writes a whole-file plan; the pile fit re-plans it

`tdy fit drink_measures.tdy.sql raw/all_drinks.csv` reads the whole file and says nothing of a split
("raw/all_drinks.csv fits `drink_measures`", wrote the sidecar). `tdy fit drink_measures.tdy.sql`
then re-plans that sidecar with the window (`[spec.extraction.region] start = 0 end = 785`) and the
same REVIEW as attempt 1. No target option turns the split off.

### Attempt 3 — manual sidecar (flagged), accepted

A sidecar is per file and the two targets need two different unpivots of the same file, so the file
is copied twice: `raw/ingredients/all_drinks.csv`, `raw/measures/all_drinks.csv`. For each:
`tdy fit <target> <file>` (tdy writes the whole-file plan, unpivot included), then one edit by hand
in the sidecar, `method = "heuristic"` -> `method = "manual"`, so the pile fit keeps it:

```
raw/measures/all_drinks.csv REVIEW    (hand-written spec)  row_id<-"col_1"  drink<-"strDrink"  id_drink<-"idDrink"  slot<-the header of 15 columns  measure<-the cells of 15 columns
    note: the split found a run of 339 line(s) at lines 787–1125 outside the proper block; this spec reads the whole file
    REVIEW: this spec reads the whole file including a table-shaped run at lines 787–1125 — accept only if that is intended
```

Acceptances (2), both the same judgement — the file is one table, the blank line is inside a quoted cell:
- `tdy fit drink_ingredients.tdy.sql --accept raw/ingredients/all_drinks.csv`
- `tdy fit drink_measures.tdy.sql --accept raw/measures/all_drinks.csv`

`cocktails.sql`: join on row_id/drink/id_drink/slot number, both present, `date_modified` written
as `…T…Z`. Result (`cocktails.compare.txt`): 2104 published rows, 1981 from tdy.

- **123 keys only in published.** In every one the raw `strMeasureN` cell is the one character
  `"\n"` (a quoted line break). readr keeps it as a value (its trim evidently leaves line breaks), so the
  script's `!is.na(measure)` keeps the row; tdy trims every TEXT cell and reads an empty result as
  NULL, so `measure IS NOT NULL` drops it. tdy printed no note. See `SILENT_WRONG.md`.
- **31 differing cells, all `measure`**: raw `" cubes\n"`, published `"cubes\n"`, tdy `"cubes"`
  (also `\r\n`). Same trim. The trim is fixed in the spec language ("trim -> replace -> na check
  -> …" in `tdy schema`), so neither the target nor a sidecar can keep the line break, and SQL
  cannot bring it back.
- Everything else on the 1981 shared keys is equal (18043 exact, 3717 both missing).

Outcome PARTIAL: 1981 of 2104 rows; 31 of 21791 cells differ on the shared rows.

## boston_cocktails.csv

### Attempt 1 — fits, no review; `_row` is not the recipe's row

`boston_ingredients.tdy.sql`, `boston_measures.tdy.sql` with `provenance = 'true'`, expecting `_row`
to be the record's position in the file (the published `row_id`). Under the wide reading `_row`
numbers the *unpivoted* rows: Gauguin's six slots are `_row` 1–6, Fort Lauderdale starts at 7.
First output had `row_id` 1, 2, 3, … per ingredient.

### Attempt 2 — IDENTICAL

`row_id = (_row - 1) / 6 + 1` in SQL (six keys per recipe, NULL cells kept as rows, so the
arithmetic is exact). Compare: 3643 rows both sides, equal key sets (row_id, ingredient_number),
14572 cells exact, 0 different. Leading spaces in the raw (`, Light Rum`) are trimmed by tdy as by
readr; no cell of this file holds a line break.
