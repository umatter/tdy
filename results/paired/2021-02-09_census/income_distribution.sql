WITH r AS (
  SELECT _row, year, number, income_median, income_med_moe, income_mean, income_mean_moe, income_bracket, income_distribution,
         last_value(CASE WHEN year ~ '^[A-Z]{2}' THEN year END) IGNORE NULLS OVER (ORDER BY _row) AS label
  FROM dataset('h17.tdy.sql')
)
SELECT CAST(substr(year, 1, 4) AS INT) AS year,
       CASE WHEN label = 'ALL RACES' THEN 'All Races'
            WHEN label = 'BLACK ALONE OR IN COMBINATION' THEN 'Black Alone or in Combination'
            WHEN label = 'ASIAN ALONE OR IN COMBINATION' THEN 'Asian Alone or in Combination'
            WHEN label LIKE 'WHITE%NOT HISPANIC%' THEN 'White Alone, Not Hispanic'
            WHEN label LIKE 'WHITE%' THEN 'White Alone'
            WHEN label LIKE 'BLACK%' THEN 'Black Alone'
            WHEN label LIKE 'ASIAN%' THEN 'Asian Alone'
            WHEN label LIKE 'HISPANIC%' THEN 'Hispanic (Any Race)' END AS race,
       number * 1000 AS number, income_median, income_med_moe, income_mean, income_mean_moe,
       income_bracket, income_distribution
FROM r
WHERE year ~ '^[0-9]{4}( \(.*)?$' AND year NOT LIKE '2017 (%' AND year NOT LIKE '%(38%' AND income_distribution IS NOT NULL
ORDER BY _row
