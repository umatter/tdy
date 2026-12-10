CREATE TABLE species_new (
  species_id   TEXT NOT NULL,
  species_name TEXT NOT NULL,
  taxa         TEXT NOT NULL
) WITH (files = 'raw/species_new.txt', plans = 'lock');
