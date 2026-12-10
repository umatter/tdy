-- Urban Institute, family income at the 10th, 50th and 90th percentile by year.
CREATE TABLE income_time (
  year          BIGINT NOT NULL OPTIONS(matches = 'Year'),
  percentile    TEXT   NOT NULL OPTIONS(from = 'header', keys = '10th Percentile, 50th Percentile, 90th Percentile'),
  income_family DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/IncomeDistribution/*.xlsx', plans = 'lock');
