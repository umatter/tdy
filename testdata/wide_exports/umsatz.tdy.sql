-- Revenue per canton and year, out of exports that mostly carry one COLUMN
-- per year. The two `from` options declare that reading: in a member with
-- neither a `jahr` nor an `umsatz` column, the header cells that read as
-- BIGINT are the years and the cells under them are the revenue. Nothing in
-- such a file says "Umsatz" — this declaration does, which is why it is here,
-- reviewed, and not something the planner may assume.
CREATE TABLE umsatz (
  kanton TEXT          NOT NULL,
  jahr   BIGINT        NOT NULL OPTIONS(from = 'header'),
  umsatz DECIMAL(12,2)          OPTIONS(from = 'cells')
)
WITH (files = 'umsatz-*.csv');
