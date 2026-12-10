-- Census table H-3 (mean income of each fifth and of the top 5 percent), six workbooks.
-- The header cells hold a line break ("Lowest<LF>fifth"), and `keys` is matched as written,
-- so the line breaks below are part of the key names.
-- The header row repeats above every stacked sub-table (no blank row between them); its cells
-- are declared as missing-value tokens so those rows read as year = 'Year' with NULL values,
-- and the query drops them. Section label rows (race, '2019 Dollars') are rows with only `year`.
CREATE TABLE h03 (
  year            TEXT   OPTIONS(matches = 'Year'),
  income_quintile TEXT NOT NULL OPTIONS(from = 'header', keys = 'Lowest
fifth, Second
fifth, Middle
fifth, Fourth
fifth, Highest
fifth, Top 5
percent'),
  income_dollars  DOUBLE OPTIONS(from = 'cells', na_values = 'Lowest
fifth, Second
fifth, Middle
fifth, Fourth
fifth, Highest
fifth, Top 5
percent')
) WITH (files = 'raw_h03/*.xlsx', provenance = 'true', plans = 'lock');
