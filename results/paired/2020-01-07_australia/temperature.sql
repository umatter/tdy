WITH t AS (SELECT * FROM dataset('temps.tdy.sql')),
     site AS (SELECT _member, site_name FROM t WHERE site_name IS NOT NULL)   -- the one row per file that names the station
SELECT split_part(site.site_name, ' ', 1) AS city_name, t.date, t.temperature,
       CASE WHEN t._member LIKE 'raw/tmin.%' THEN 'min' ELSE 'max' END AS temp_type,
       site.site_name
FROM t JOIN site ON site._member = t._member
WHERE t.date IS NOT NULL
