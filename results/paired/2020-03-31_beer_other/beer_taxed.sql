WITH m AS (
  SELECT CAST(regexp_match(_member, '(\d{4})-(\d{2})\.xlsx$')[1] AS INT) AS year,
         CAST(regexp_match(_member, '(\d{4})-(\d{2})\.xlsx$')[2] AS INT) AS month, _row,
         CASE WHEN type IS NULL AND removal_group LIKE 'TOTAL%Removals' THEN 'Total Removals'
              ELSE replace(type, '&', 'and') END AS raw_type,
         month_current, month_prior_year, ytd_current, ytd_prior_year
  FROM dataset('monthly.tdy.sql')
  WHERE month_current IS NOT NULL  -- the script's filter(!is.na(x5)); drops 2019-07 'For vessels and aircraft'
), recode (raw_type, tax_status, type) AS (VALUES
  ('Production', 'Totals', 'Production'),
  ('In bottles and cans', 'Taxable', 'In bottles and cans'),
  ('In kegs', 'Taxable', 'In barrels and kegs'),
  ('Tax Determined, Premises Use', 'Taxable', 'Tax Determined, Premises Use'),
  ('TOTAL Taxable Removals', 'Sub Total Taxable', 'Sub Total Taxable'),
  ('For export', 'Tax Free', 'For export'),
  ('For vessels and aircraft', 'Tax Free', 'For vessels and aircraft'),
  ('Consumed on brewery premises', 'Tax Free', 'Consumed on brewery premises'),
  ('TOTAL Tax-Free Removals', 'Sub Total Tax-Free', 'Sub Total Tax-Free'),
  ('Total Removals', 'Totals', 'Total Removals'),
  ('Stocks On Hand End-of-Month', 'Totals', 'Stocks On Hand end-of-month:')
)
SELECT 'Barrels Produced' AS data_type, r.tax_status, m.year, m.month, r.type,
       m.month_current, m.month_prior_year, m.ytd_current, m.ytd_prior_year,
       '$3.50/$16 per barrel' AS tax_rate
FROM m LEFT JOIN recode r ON m.raw_type = r.raw_type
ORDER BY m.year, m.month, m._row
