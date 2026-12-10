CREATE TABLE fresh (
  country TEXT NOT NULL,
  code TEXT,
  n BIGINT
) WITH (files = 'data/c.csv', plans = 'lock');
