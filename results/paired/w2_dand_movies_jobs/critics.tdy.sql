CREATE TABLE critics (
  ranking                  BIGINT NOT NULL,
  critic_score             BIGINT NOT NULL,
  title                    TEXT   NOT NULL,
  number_of_critic_ratings BIGINT NOT NULL
) WITH (files = 'raw/critics/*.tsv', plans = 'lock');
