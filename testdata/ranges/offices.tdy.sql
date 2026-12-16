-- Sales per region and year. In the workbooks the table is printed twice on
-- one sheet, side by side, above a table of percentages under the same header:
-- `ranges` says which cells are this dataset, and each range is a member of
-- its own (`offices-2022.xlsx#1`, `#2`). It says nothing about the csv.
CREATE TABLE offices (
  region TEXT   NOT NULL OPTIONS(matches = 'Region'),
  year   BIGINT NOT NULL OPTIONS(from = 'header'),
  amount BIGINT NOT NULL OPTIONS(from = 'cells')
)
WITH (files = 'offices-*.csv, offices-*.xlsx', ranges = 'B3:D5, F3:H5');
