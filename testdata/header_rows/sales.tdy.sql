-- Sales by region, year and quarter, out of exports whose header is two rows:
-- the year in a cell over its quarters, the quarters under it. `header_rows`
-- declares the height — nothing in a file says how many of its leading rows
-- are header — and `row` says which row each key is in. `Total` sits under a
-- year too and is not listed in `keys`, so it is left out.
CREATE TABLE sales (
  region  TEXT   NOT NULL OPTIONS(matches = 'Region'),
  year    BIGINT NOT NULL OPTIONS(from = 'header', row = '1'),
  quarter TEXT   NOT NULL OPTIONS(from = 'header', row = '2', keys = 'Q1, Q2, Q3, Q4'),
  amount  BIGINT NOT NULL OPTIONS(from = 'cells')
)
WITH (files = 'sales-*.csv, sales-*.xlsx', header_rows = '2');
