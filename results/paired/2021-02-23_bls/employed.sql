-- employed.csv from the six BLS workbooks. `occupation` is the joined header "year|major|minor".
WITH d AS (
  SELECT industry, industry_total, employ_n, _member, _row, occupation,
         CAST(split_part(occupation, '|', 1) AS INT) AS year,
         replace(replace(replace(split_part(occupation, '|', 2), chr(10), ' '), chr(13), ''), '- ', '') AS major_occupation,
         replace(replace(replace(split_part(occupation, '|', 3), chr(10), ' '), chr(13), ''), '- ', '') AS minor_occupation,
         lag(industry) OVER (PARTITION BY _member, occupation ORDER BY _row) AS prev_industry
  FROM dataset('employed.tdy.sql')
), s AS (
  -- a section's label (TOTAL, Men, Women, ...) is the one-cell row above its first industry
  SELECT *, last_value(CASE WHEN industry = 'Agriculture and related' THEN prev_industry END) IGNORE NULLS
              OVER (PARTITION BY _member, occupation ORDER BY _row) AS race_gender
  FROM d
)
SELECT industry, major_occupation, minor_occupation, race_gender,
       industry_total * 1000 AS industry_total, employ_n * 1000 AS employ_n, year
FROM s WHERE race_gender IS NOT NULL
UNION ALL
-- the published table also keeps the blank spacer row above each later section label as an
-- all-NA record; tdy drops a sheet's blank rows, so those records are re-created here
SELECT CAST(NULL AS VARCHAR) AS industry, major_occupation, minor_occupation, race_gender,
       CAST(NULL AS BIGINT) AS industry_total, CAST(NULL AS BIGINT) AS employ_n, year
FROM s WHERE race_gender IS NOT NULL AND industry_total IS NULL AND employ_n IS NULL
