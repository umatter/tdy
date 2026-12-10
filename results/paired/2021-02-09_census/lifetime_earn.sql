SELECT last_value(col_1) IGNORE NULLS OVER (ORDER BY _row) AS gender, col_2 AS race, col_3 AS lifetime_earn
FROM dataset('lifetime_earn.tdy.sql')
WHERE col_2 IS NOT NULL
