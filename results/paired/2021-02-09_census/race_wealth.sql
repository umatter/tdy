SELECT CASE WHEN _member LIKE '%#1' THEN 'Average' ELSE 'Median' END AS type, year, race, wealth_family
FROM dataset('race_wealth.tdy.sql')
