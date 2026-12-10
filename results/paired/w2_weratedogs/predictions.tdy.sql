CREATE TABLE predictions (
  tweet_id TEXT NOT NULL,
  jpg_url  TEXT NOT NULL,
  p1       TEXT NOT NULL,
  p1_conf  DOUBLE NOT NULL,
  p1_dog   BOOLEAN NOT NULL
) WITH (files = 'raw/image_predictions.txt', plans = 'lock');
