-- Mr. Boston recipes, one row per recipe and measure slot; _row is the recipe's position in the file.
CREATE TABLE boston_measures (
  name     TEXT NOT NULL,
  category TEXT,
  slot     TEXT NOT NULL OPTIONS(from = 'header', keys = 'measurement-1, measurement-2, measurement-3, measurement-4, measurement-5, measurement-6'),
  measure TEXT OPTIONS(from = 'cells')
) WITH (files = 'raw/mr-boston-flattened.csv', provenance = 'true', plans = 'lock');
