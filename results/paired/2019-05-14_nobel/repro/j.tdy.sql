CREATE TABLE j (
  laureate_id BIGINT OPTIONS(matches = 'Laureate ID'),
  journal     TEXT   OPTIONS(matches = 'Journal')
) WITH (files = 'journal.csv');
