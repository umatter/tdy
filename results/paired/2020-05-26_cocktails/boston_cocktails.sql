-- _row counts the rows of the unpivoted member (six per recipe, in file order), so the
-- recipe's position in the file, which the published row_id is, is (_row - 1) / 6 + 1.
SELECT i.name, i.category, (i._row - 1) / 6 + 1 AS row_id,
       CAST(replace(i.slot, 'ingredient-', '') AS INT) AS ingredient_number, i.ingredient, m.measure
FROM dataset('boston_ingredients.tdy.sql') i
JOIN dataset('boston_measures.tdy.sql') m
  ON m._row = i._row AND m.name = i.name
 AND replace(m.slot, 'measurement-', '') = replace(i.slot, 'ingredient-', '')
WHERE i.ingredient IS NOT NULL AND m.measure IS NOT NULL
ORDER BY 3, 4
