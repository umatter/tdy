-- The published summary drops a county-year when commuting_zone, metro_area or land_area is
-- missing (na.omit ran before those columns were removed; the script on disk removes them first).
WITH full_df AS (
SELECT p.year, p.state, p.county_name, p.urbanicity, p.region, p.division,
       p.commuting_zone, p.metro_area, p.land_area,
       CASE p.series WHEN 'total_pop_15to64' THEN 'Total' WHEN 'female_pop_15to64' THEN 'Female' WHEN 'male_pop_15to64' THEN 'Male' WHEN 'asian_pop_15to64' THEN 'Asian' WHEN 'black_pop_15to64' THEN 'Black' WHEN 'latino_pop_15to64' THEN 'Latino' WHEN 'native_pop_15to64' THEN 'Native American' WHEN 'other_pop_15to64' THEN 'Other' WHEN 'white_pop_15to64' THEN 'White' END AS pop_category,
       p.population, x.pretrial_population
FROM dataset('population.tdy.sql') p
LEFT JOIN dataset('pretrial.tdy.sql') x
  ON x.yfips = p.yfips AND replace(x.series, '_jail_pretrial', '') = replace(p.series, '_pop_15to64', '')
)
SELECT year, urbanicity, pop_category, sum(pretrial_population) / sum(population) * 100000 AS rate_per_100000
FROM full_df
WHERE urbanicity IS NOT NULL AND region IS NOT NULL AND division IS NOT NULL
  AND commuting_zone IS NOT NULL AND metro_area IS NOT NULL AND land_area IS NOT NULL
  AND population IS NOT NULL AND pretrial_population IS NOT NULL
GROUP BY year, urbanicity, pop_category
ORDER BY 1, 2, 3
