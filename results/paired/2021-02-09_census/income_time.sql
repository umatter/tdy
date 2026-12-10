SELECT CAST(year AS INT) AS year, split_part(percentile, ' ', 1) AS percentile, income_family FROM dataset('income_time.tdy.sql')
