SELECT ranking, critic_score, title, number_of_critic_ratings, audience_score,
       audience_rating, review_url, review, poster_url
FROM dataset('full.tdy.sql')
