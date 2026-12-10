SELECT id_str AS tweet_id,
       to_char(created_at, '%Y-%m-%d %H:%M:%S+00:00') AS created,
       retweet_count AS retweet,
       favorite_count AS favorite,
       full_text AS text,
       date_part('year', created_at) AS year,
       date_part('month', created_at) AS month,
       to_char(created_at, '%A') AS weekday,
       date_part('hour', created_at) AS hour
FROM dataset('tweets.tdy.sql')
WHERE NOT starts_with(full_text, 'RT') AND NOT starts_with(full_text, '@')
