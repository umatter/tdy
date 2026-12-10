CREATE TABLE student_debt_pct (
  year          BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  race          TEXT   NOT NULL OPTIONS(from = 'header', keys = 'White, Black, Hispanic'),
  loan_debt_pct DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw_urban/StudentLoans/*.xlsx', exclude = 'raw_urban/StudentLoans/StudentLoans.xlsx#1', plans = 'lock');
