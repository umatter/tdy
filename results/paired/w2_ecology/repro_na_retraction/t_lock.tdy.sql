CREATE TABLE t_lock (
  country TEXT NOT NULL,
  code TEXT,
  n BIGINT
) WITH (files = 'data/c.csv', plans = 'lock');
