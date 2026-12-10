WITH w AS (
  SELECT 1 AS "DNA", * FROM dataset('w_141G6.tdy.sql')
  UNION ALL SELECT 2, * FROM dataset('w_152F7.tdy.sql')
  UNION ALL SELECT 3, * FROM dataset('w_230E8.tdy.sql')
  UNION ALL SELECT 4, * FROM dataset('w_285E6.tdy.sql')
)
SELECT w."DNA", w.line, w.tg, w.sex, w.age, w.weight, b.bp, w.cage
FROM w JOIN dataset('bp.tdy.sql') b
  ON w.line = '#' || b.line_1 || '-' || b.line_2 || '-' || b.line_3
WHERE w.line IS NOT NULL AND w.tg IS NOT NULL AND w.sex IS NOT NULL
  AND w.age IS NOT NULL AND w.weight IS NOT NULL AND w.cage IS NOT NULL
