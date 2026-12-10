CREATE TABLE reviews (
  title      TEXT NOT NULL,
  review_url TEXT NOT NULL,
  review     TEXT NOT NULL
) WITH (files = 'raw/join/movies_review_text.csv', plans = 'lock');
