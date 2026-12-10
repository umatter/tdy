-- Urban Institute, family wealth of the 1943-51 cohort by race: block 1 average, block 2 median.
-- One column per survey year; the race column has no header cell.
CREATE TABLE lifetime_wealth (
  race            TEXT   NOT NULL OPTIONS(matches = 'col_1'),
  year            BIGINT NOT NULL OPTIONS(from = 'header'),
  wealth_lifetime DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/WealthbyRaceoverLifetime/*.xlsx', provenance = 'true', plans = 'lock');
