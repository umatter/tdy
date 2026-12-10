-- continent: the published column comes from the R package countrycode (not on disk).
-- Substitute: the raw file's own Continent column (OWID, stated once per entity on its 2015 row),
-- with North/South America recoded to countrycode's 'Americas'.
WITH c AS (
  SELECT entity, CASE WHEN continent IN ('North America', 'South America') THEN 'Americas' ELSE continent END AS continent
  FROM dataset('landline.tdy.sql') WHERE continent IS NOT NULL
)
SELECT d.entity, d.code, d.year, d.total_pop, d.gdp_per_cap, d.landline_subs, c.continent
FROM dataset('landline.tdy.sql') d JOIN c ON c.entity = d.entity
WHERE d.year >= 1990 AND c.continent <> 'Antarctica'
ORDER BY d.entity, d.year
