SELECT laureate_id, laureate_name, prize_year, title, pub_year, paper_id, doi, journal, affiliation,
       is_prize_winning_paper,
       CASE WHEN _member LIKE '%Chemistry%' THEN 'chemistry'
            WHEN _member LIKE '%Medicine%'  THEN 'medicine'
            WHEN _member LIKE '%Physics%'   THEN 'physics' END AS category
FROM dataset('pubs.tdy.sql')
