WITH r AS (
  SELECT _member, _row, year, number, income_quintile, income_dollars,
         last_value(CASE WHEN year LIKE '% Dollars' THEN year END) IGNORE NULLS
           OVER (PARTITION BY _member ORDER BY _row) AS dollar_type,
         last_value(CASE WHEN year LIKE 'Asian%' OR year LIKE 'Black%' OR year LIKE 'White%' THEN year END) IGNORE NULLS
           OVER (PARTITION BY _member ORDER BY _row) AS label
  FROM dataset('h01.tdy.sql')
)
SELECT CAST(substr(year, 1, 4) AS INT) AS year,
       CASE WHEN _member LIKE '%h01ar.xlsx' THEN 'All Races'
            WHEN _member LIKE '%h01h.xlsx' THEN 'Hispanic'
            WHEN label LIKE '%or in Combination' THEN label
            WHEN label LIKE 'Asian%' THEN 'Asian Alone'
            WHEN label LIKE 'Black%' THEN 'Black Alone'
            WHEN label LIKE 'White%Not Hispanic%' THEN 'White, Not Hispanic'
            WHEN label LIKE 'White%' THEN 'White Alone' END AS race,
       dollar_type,
       number * 1000 AS number,
       CASE WHEN income_quintile LIKE '%top 5 percent%' THEN 'Top 5%' ELSE income_quintile END AS income_quintile,
       income_dollars
FROM r
WHERE number IS NOT NULL AND year NOT LIKE '2017 (%' AND year NOT LIKE '%(38%'
ORDER BY _member, _row
