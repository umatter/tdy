WITH s AS (
  SELECT state, CAST(replace(year, '**', '') AS INT) AS year, barrels, 'On Premises' AS type FROM dataset('premise.tdy.sql')
  UNION ALL SELECT state, CAST(year AS INT), barrels, 'Bottles and Cans' FROM dataset('bottles.tdy.sql')
  UNION ALL SELECT state, CAST(year AS INT), barrels, 'Kegs and Barrels' FROM dataset('kegs.tdy.sql')
)
SELECT * FROM s
UNION ALL SELECT 'total', year, sum(barrels), type FROM s GROUP BY year, type
