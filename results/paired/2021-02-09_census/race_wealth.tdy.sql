-- Urban Institute, family wealth by race: block 1 is the average, block 2 the median
-- (the block titles say so; they are title lines above each header). _member tells them apart.
CREATE TABLE race_wealth (
  year          BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  race          TEXT   NOT NULL OPTIONS(from = 'header', keys = 'Non-White, White, Black, Hispanic'),
  wealth_family DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/WealthbyRace/*.xlsx', provenance = 'true', plans = 'lock');
