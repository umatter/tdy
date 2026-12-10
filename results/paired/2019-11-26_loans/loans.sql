WITH m AS (
  SELECT *, CASE WHEN _member = 'raw/Default_Recoveries_PCA.xls' THEN 'fy15q4'
                 ELSE regexp_replace(lower(_member), '^.*(fy\d\dq\d)\.xlsx?$', '\1') END AS fq
  FROM dataset('loans.tdy.sql')
)
SELECT agency_name,
       CAST(substr(fq, 3, 2) AS INT) AS year, CAST(substr(fq, 6, 1) AS INT) AS quarter,
       nullif(starting, 0) AS starting, nullif(added, 0) AS added, nullif(total, 0) AS total,
       nullif(consolidation, 0) AS consolidation, nullif(rehabilitation, 0) AS rehabilitation,
       nullif(voluntary_payments, 0) AS voluntary_payments, nullif(wage_garnishments, 0) AS wage_garnishments
FROM m
WHERE starting IS NOT NULL AND agency_name <> 'Total'
ORDER BY year, quarter, _row
