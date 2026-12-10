-- Urban Institute, lifetime earnings by gender and race: a sheet with no header row at all.
CREATE TABLE lifetime_earn (
  col_1 TEXT,
  col_2 TEXT,
  col_3 BIGINT
) WITH (files = 'raw_urban/LifetimeEarnings/*.xlsx', provenance = 'true', plans = 'lock');
