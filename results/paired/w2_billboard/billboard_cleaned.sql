SELECT CAST(date_part('year', date_entered) AS BIGINT) AS year,
       artist, time, track,
       CAST(date_entered + CAST(7 * (CAST(regexp_replace(week, '[^0-9]', '', 'g') AS INT) - 1) || ' days' AS INTERVAL) AS DATE) AS date,
       CAST(regexp_replace(week, '[^0-9]', '', 'g') AS BIGINT) AS week,
       rank
FROM dataset('billboard.tdy.sql')
WHERE rank IS NOT NULL
  AND week <> 'x76th.week'
  AND date_part('year', date_entered) = 2000
