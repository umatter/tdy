-- Urban Institute, average family liquid retirement savings. The year column has no header cell.
CREATE TABLE retirement (
  year       BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  race       TEXT   NOT NULL OPTIONS(from = 'header', keys = 'White, Black, Hispanic'),
  retirement DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/Retirement/*.xlsx', plans = 'lock');
