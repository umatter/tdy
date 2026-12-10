SELECT p.year, p.state, p.county_name, p.urbanicity, p.region, p.division,
       CASE p.series WHEN 'total_pop_15to64' THEN 'Total' WHEN 'female_pop_15to64' THEN 'Female' WHEN 'male_pop_15to64' THEN 'Male' WHEN 'asian_pop_15to64' THEN 'Asian' WHEN 'black_pop_15to64' THEN 'Black' WHEN 'latino_pop_15to64' THEN 'Latino' WHEN 'native_pop_15to64' THEN 'Native American' WHEN 'other_pop_15to64' THEN 'Other' WHEN 'white_pop_15to64' THEN 'White' END AS pop_category,
       p.population, x.pretrial_population
FROM dataset('population.tdy.sql') p
LEFT JOIN dataset('pretrial.tdy.sql') x
  ON x.yfips = p.yfips AND replace(x.series, '_jail_pretrial', '') = replace(p.series, '_pop_15to64', '')
