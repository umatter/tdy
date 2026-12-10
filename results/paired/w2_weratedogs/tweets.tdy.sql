CREATE TABLE tweets (
  id_str         TEXT NOT NULL,
  created_at     TIMESTAMP WITH TIME ZONE NOT NULL,
  retweet_count  BIGINT NOT NULL,
  favorite_count BIGINT NOT NULL,
  full_text      TEXT NOT NULL OPTIONS(whitespace = 'keep')
) WITH (files = 'raw/tweet_json.txt', timezone = '+00:00', plans = 'lock');
