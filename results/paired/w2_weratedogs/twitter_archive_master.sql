SELECT t.id_str AS tweet_id,
       to_char(t.created_at, '%Y-%m-%d %H:%M:%S+00:00') AS created,
       t.retweet_count AS retweet,
       t.favorite_count AS favorite,
       t.full_text AS text,
       date_part('year', t.created_at) AS year,
       date_part('month', t.created_at) AS month,
       to_char(t.created_at, '%A') AS weekday,
       date_part('hour', t.created_at) AS hour,
       a.rating_numerator, a.name, p.jpg_url, p.p1 AS breed,
       round(p.p1_conf, 2) AS confidence_score
FROM dataset('tweets.tdy.sql') t
JOIN dataset('archive.tdy.sql') a ON t.id_str = a.tweet_id
JOIN dataset('predictions.tdy.sql') p ON a.tweet_id = p.tweet_id
WHERE NOT starts_with(t.full_text, 'RT') AND NOT starts_with(t.full_text, '@')
  AND a.rating_numerator < 50 AND p.p1_conf >= 0.59 AND p.p1_dog
