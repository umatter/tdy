WITH s AS (
  SELECT CAST(regexp_match(_member, '(\d{4})\.xlsx$')[1] AS INT) AS year, _row,
         replace(CASE WHEN trim(brewer_size) IN ('0 Barrels', 'Zero barrels') THEN 'Under 1 Barrel' ELSE trim(brewer_size) END, ' (5)', '') AS brewer_size,
         n_of_brewers, total_barrels, taxable_removals, total_shipped
  FROM dataset('size.tdy.sql')
  WHERE taxable_removals IS NOT NULL
)
SELECT year, brewer_size, n_of_brewers, total_barrels, taxable_removals, total_shipped FROM (
  SELECT year, _row, brewer_size, n_of_brewers, total_barrels, taxable_removals,
         CAST(regexp_match(total_shipped, '[0-9]+')[1] AS DOUBLE) AS total_shipped FROM s
  UNION ALL
  SELECT year, 1000000, 'Total', sum(n_of_brewers), sum(total_barrels), sum(taxable_removals),
         floor(sum(TRY_CAST(total_shipped AS DOUBLE))) FROM s GROUP BY year
) ORDER BY year, _row
