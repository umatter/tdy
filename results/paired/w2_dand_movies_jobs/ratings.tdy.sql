CREATE TABLE ratings (
  ranking                  BIGINT NOT NULL,
  critic_score             BIGINT NOT NULL,
  title                    TEXT   NOT NULL,
  number_of_critic_ratings BIGINT NOT NULL,
  title_aud                TEXT   NOT NULL,
  audience_score           BIGINT NOT NULL,
  audience_rating          BIGINT NOT NULL
) WITH (files = 'raw/join/critics_audience_ratings.csv', plans = 'lock');
