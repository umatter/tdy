SELECT CASE WHEN _member LIKE '%#1' THEN 'Average' ELSE 'Median' END AS type, race, year, wealth_lifetime
FROM dataset('lifetime_wealth.tdy.sql')
