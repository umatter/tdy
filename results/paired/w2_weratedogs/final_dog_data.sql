SELECT a.tweet_id, a.rating_numerator, a.name, p.jpg_url, p.p1 AS breed,
       round(p.p1_conf, 2) AS confidence_score
FROM dataset('archive.tdy.sql') a
JOIN dataset('predictions.tdy.sql') p ON a.tweet_id = p.tweet_id
WHERE a.rating_numerator < 50 AND p.p1_conf >= 0.59 AND p.p1_dog
