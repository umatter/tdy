CREATE TABLE pubs (
  laureate_id            BIGINT OPTIONS(matches = 'Laureate ID'),
  laureate_name          TEXT   OPTIONS(matches = 'Laureate name'),
  prize_year             BIGINT OPTIONS(matches = 'Prize year'),
  title                  TEXT   OPTIONS(matches = 'Title'),
  pub_year               BIGINT OPTIONS(matches = 'Pub year'),
  paper_id               BIGINT OPTIONS(matches = 'Paper ID'),
  doi                    TEXT   OPTIONS(matches = 'DOI'),
  journal                TEXT   OPTIONS(matches = 'Journal'),
  affiliation            TEXT   OPTIONS(matches = 'Affiliation'),
  is_prize_winning_paper TEXT   OPTIONS(matches = 'Is prize-winning paper')
) WITH (files = 'raw/* publication record.csv', provenance = 'true', plans = 'lock');
