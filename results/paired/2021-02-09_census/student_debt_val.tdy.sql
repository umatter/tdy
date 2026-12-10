-- Urban Institute, student loans workbook: block 1 is the average debt, block 2 the share of
-- families with debt (same layout, split at blank rows). One target per measure.
CREATE TABLE student_debt_val (
  year      BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  race      TEXT   NOT NULL OPTIONS(from = 'header', keys = 'White, Black, Hispanic'),
  loan_debt DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/StudentLoans/*.xlsx', exclude = 'raw_urban/StudentLoans/StudentLoans.xlsx#2', plans = 'lock');
