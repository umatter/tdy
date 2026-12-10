CREATE TABLE commute (
  city    TEXT NOT NULL OPTIONS(matches = 'City'),
  n       BIGINT NOT NULL OPTIONS(matches = 'Number of workers who commuted by bicycle, Number of workers who walked to work'),
  percent DOUBLE OPTIONS(matches = 'Percentage of workers'),
  moe     DOUBLE OPTIONS(matches = 'Margin of error (±)2')
) WITH (files = 'raw/supplemental-table*.xlsx', provenance = 'true', plans = 'lock');
