CREATE TABLE posters (
  ranking    BIGINT NOT NULL,
  title      TEXT   NOT NULL,
  poster_url TEXT   NOT NULL
) WITH (files = 'raw/join/movie_poster_urls.csv', plans = 'lock');
