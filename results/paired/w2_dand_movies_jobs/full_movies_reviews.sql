SELECT r.ranking, r.critic_score, r.title, r.number_of_critic_ratings,
       r.audience_score, r.audience_rating, v.review_url, v.review, p.poster_url
FROM dataset('ratings.tdy.sql') r
FULL JOIN dataset('reviews.tdy.sql') v ON r.title = v.title
JOIN dataset('posters.tdy.sql') p ON r.ranking = p.ranking
