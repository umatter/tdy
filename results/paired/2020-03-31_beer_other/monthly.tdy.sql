-- TTB monthly beer statistics, 2018-2019 workbooks. Labels sit in unnamed columns B-D (merged
-- cells, no header cell), so they are named as tdy names a headerless column: col_3, col_4.
CREATE TABLE monthly (
  removal_group    TEXT OPTIONS(matches = 'col_3'),
  type             TEXT OPTIONS(matches = 'col_4'),
  month_current    DOUBLE OPTIONS(matches = 'Current Month'),
  month_prior_year DOUBLE OPTIONS(matches = 'Prior Year Current Month'),
  ytd_current      DOUBLE OPTIONS(matches = 'Current Year Cumulative to Date', na_values = '.'),
  ytd_prior_year   DOUBLE OPTIONS(matches = 'Prior Year Cumulative to Date', na_values = '.')
) WITH (files = 'raw/monthly/*.xlsx', provenance = 'true', plans = 'lock');
