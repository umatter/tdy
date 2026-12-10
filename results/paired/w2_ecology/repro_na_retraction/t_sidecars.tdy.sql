CREATE TABLE t_sidecars (
  country TEXT NOT NULL,
  code TEXT,
  n BIGINT
) WITH (files = 'data/c.csv', plans = 'sidecars');
