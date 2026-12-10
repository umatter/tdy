WITH r AS (
  SELECT _member, _row, year, number, income_quintile, income_share,
         last_value(CASE WHEN year LIKE 'Asian%' OR year LIKE 'Black%' OR year LIKE 'White%' THEN year END) IGNORE NULLS
           OVER (PARTITION BY _member ORDER BY _row) AS label
  FROM dataset('h02.tdy.sql')
)
SELECT CAST(substr(year, 1, 4) AS INT) AS year,
       CASE WHEN _member LIKE '%h02ar.xlsx' THEN 'All Races'
            WHEN _member LIKE '%h02h.xlsx' THEN 'Hispanic'
            WHEN label LIKE '%or in Combination' THEN label
            WHEN label LIKE 'Asian%' THEN 'Asian Alone'
            WHEN label LIKE 'Black%' THEN 'Black Alone'
            WHEN label LIKE 'White%Not Hispanic%' THEN 'White, Not Hispanic'
            WHEN label LIKE 'White%' THEN 'White Alone' END AS race,
       number * 1000 AS number,
       CASE WHEN income_quintile = 'Top 5 percent' THEN 'Top 5%' ELSE split_part(income_quintile, ' ', 1) END AS income_quintile,
       income_share
FROM r
WHERE number IS NOT NULL AND year NOT LIKE '2017 (%' AND year NOT LIKE '%(38%'
ORDER BY _member, _row
