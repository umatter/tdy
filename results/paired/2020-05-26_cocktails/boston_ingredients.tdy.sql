-- Mr. Boston recipes, one row per recipe and ingredient slot; _row is the recipe's position in the file.
CREATE TABLE boston_ingredients (
  name     TEXT NOT NULL,
  category TEXT,
  slot     TEXT NOT NULL OPTIONS(from = 'header', keys = 'ingredient-1, ingredient-2, ingredient-3, ingredient-4, ingredient-5, ingredient-6'),
  ingredient TEXT OPTIONS(from = 'cells')
) WITH (files = 'raw/mr-boston-flattened.csv', provenance = 'true', plans = 'lock');
