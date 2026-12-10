WITH r AS (
  SELECT _member, _row, year, income_quintile, income_dollars,
         sum(CASE WHEN year = '2019 Dollars' THEN 1 ELSE 0 END)
           OVER (PARTITION BY _member ORDER BY _row) AS n2019,
         last_value(CASE WHEN year = '2019 Dollars' OR year LIKE 'Asian%' OR year LIKE 'Black%' OR year LIKE 'White%' THEN year END) IGNORE NULLS
           OVER (PARTITION BY _member ORDER BY _row) AS label
  FROM dataset('h03.tdy.sql')
)
SELECT CAST(substr(year, 1, 4) AS INT) AS year,
       CASE WHEN _member LIKE '%h03ar.xlsx' THEN 'All Races'
            WHEN _member LIKE '%h03h.xlsx' THEN 'Hispanic'
            WHEN _member LIKE '%h03w.xlsx' THEN 'White Alone'
            WHEN _member LIKE '%h03wnh.xlsx' THEN 'White, Not Hispanic'
            WHEN _member LIKE '%h03a.xlsx' AND (label IS NULL OR label = '2019 Dollars' OR label LIKE '%or in Combination') THEN 'Asian Alone or in Combination'
            WHEN _member LIKE '%h03a.xlsx' THEN 'Asian Alone'
            WHEN _member LIKE '%h03b.xlsx' AND (label IS NULL OR label = '2019 Dollars' OR label LIKE '%or in Combination') THEN 'Black Alone or in Combination'
            WHEN _member LIKE '%h03b.xlsx' THEN 'Black Alone' END AS race,
       CASE WHEN n2019 = 0 THEN 'Current Dollars' ELSE '2019 Dollars' END AS dollar_type,
       CASE WHEN income_quintile LIKE 'Top 5%' THEN 'Top 5%' ELSE split_part(income_quintile, chr(10), 1) END AS income_quintile,
       income_dollars
FROM r
WHERE year ~ '^[0-9]{4}( \(.*)?$' AND year NOT LIKE '2017 (%' AND year NOT LIKE '%(38%' AND income_dollars IS NOT NULL
ORDER BY _member, _row
