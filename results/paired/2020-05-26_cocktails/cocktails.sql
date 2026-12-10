SELECT i.row_id, i.drink, to_char(i.date_modified, '%Y-%m-%dT%H:%M:%SZ') AS date_modified, i.id_drink,
       i.alcoholic, i.category, i.drink_thumb, i.glass, i.iba, i.video,
       CAST(replace(i.slot, 'strIngredient', '') AS INT) AS ingredient_number, i.ingredient, m.measure
FROM dataset('drink_ingredients.tdy.sql') i
JOIN dataset('drink_measures.tdy.sql') m
  ON m.row_id = i.row_id AND m.drink = i.drink AND m.id_drink = i.id_drink
 AND replace(m.slot, 'strMeasure', '') = replace(i.slot, 'strIngredient', '')
WHERE i.ingredient IS NOT NULL AND m.measure IS NOT NULL
ORDER BY 1, 11
