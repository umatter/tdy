CREATE TABLE archive (
  tweet_id         TEXT NOT NULL,
  rating_numerator BIGINT NOT NULL,
  name             TEXT OPTIONS(na_values = 'None')
) WITH (files = 'raw/twitter-archive-enhanced.csv', plans = 'lock');
