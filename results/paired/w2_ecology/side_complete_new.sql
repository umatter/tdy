SELECT s.record_id,
       CAST(split_part(s.date, '/', 1) AS BIGINT) AS month,
       CAST(split_part(s.date, '/', 2) AS BIGINT) AS day,
       CAST(split_part(s.date, '/', 3) AS BIGINT) AS year,
       s.plot_id, s.species_id, s.sex,
       CAST(replace(s.hindfoot_length, '''', '') AS BIGINT) AS hindfoot_length,
       s.weight,
       split_part(sp.species_name, ' ', 1) AS genus,
       split_part(sp.species_name, ' ', 2) AS species,
       sp.taxa, p.plot_type
FROM dataset('surveys_new.tdy.sql') s
LEFT JOIN dataset('species_new.tdy.sql') sp ON sp.species_id = s.species_id
LEFT JOIN dataset('plots_new.tdy.sql') p ON CAST(replace(p.plot, 'Plot ', '') AS BIGINT) = s.plot_id
