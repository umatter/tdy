CREATE TABLE full (
  ranking                  BIGINT NOT NULL,
  critic_score             BIGINT NOT NULL,
  title                    TEXT   NOT NULL,
  number_of_critic_ratings BIGINT NOT NULL,
  audience_score           BIGINT NOT NULL,
  audience_rating          BIGINT NOT NULL,
  review_url               TEXT,
  review                   TEXT,
  poster_url               TEXT   NOT NULL
) WITH (files = 'raw/final/full_movies_reviews.csv', plans = 'lock');
