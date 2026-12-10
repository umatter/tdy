SELECT prize_year, category, prize, motivation, prize_share, laureate_id, laureate_type, full_name,
       TRY_CAST(birth_date AS DATE) AS birth_date,   -- raw holds '1898-00-00' and '1943-00-00'; published has NA there
       birth_city, birth_country, gender, organization_name, organization_city, organization_country,
       death_date, death_city, death_country
FROM dataset('winners.tdy.sql')
