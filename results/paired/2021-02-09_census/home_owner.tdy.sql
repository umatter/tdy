-- Urban Institute, homeownership rate by race. The year column has no header cell.
CREATE TABLE home_owner (
  year           BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  race           TEXT   NOT NULL OPTIONS(from = 'header', keys = 'White, Black, Hispanic'),
  home_owner_pct DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/Homeownership/*.xlsx', plans = 'lock');
