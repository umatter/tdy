WITH st(state, state_abb, state_region) AS (VALUES
  ('Alabama','AL','South'),('Alaska','AK','West'),('Arizona','AZ','West'),('Arkansas','AR','South'),('California','CA','West'),
  ('Colorado','CO','West'),('Connecticut','CT','Northeast'),('Delaware','DE','South'),('Florida','FL','South'),('Georgia','GA','South'),
  ('Hawaii','HI','West'),('Idaho','ID','West'),('Illinois','IL','North Central'),('Indiana','IN','North Central'),('Iowa','IA','North Central'),
  ('Kansas','KS','North Central'),('Kentucky','KY','South'),('Louisiana','LA','South'),('Maine','ME','Northeast'),('Maryland','MD','South'),
  ('Massachusetts','MA','Northeast'),('Michigan','MI','North Central'),('Minnesota','MN','North Central'),('Mississippi','MS','South'),('Missouri','MO','North Central'),
  ('Montana','MT','West'),('Nebraska','NE','North Central'),('Nevada','NV','West'),('New Hampshire','NH','Northeast'),('New Jersey','NJ','Northeast'),
  ('New Mexico','NM','West'),('New York','NY','Northeast'),('North Carolina','NC','South'),('North Dakota','ND','North Central'),('Ohio','OH','North Central'),
  ('Oklahoma','OK','South'),('Oregon','OR','West'),('Pennsylvania','PA','Northeast'),('Rhode Island','RI','Northeast'),('South Carolina','SC','South'),
  ('South Dakota','SD','North Central'),('Tennessee','TN','South'),('Texas','TX','South'),('Utah','UT','West'),('Vermont','VT','Northeast'),
  ('Virginia','VA','South'),('Washington','WA','West'),('West Virginia','WV','South'),('Wisconsin','WI','North Central'),('Wyoming','WY','West')),
c AS (
  SELECT split_part(city, ', ', 1) AS city, nullif(split_part(city, ', ', 2), '') AS state,
         CASE WHEN _member LIKE '%table1.xlsx' OR _member LIKE '%table4.xlsx' THEN 'Small'
              WHEN _member LIKE '%table2.xlsx' OR _member LIKE '%table5.xlsx' THEN 'Medium' ELSE 'Large' END AS city_size,
         CASE WHEN _member < 'raw/supplemental-table4.xlsx' THEN 'Bike' ELSE 'Walk' END AS mode,
         n, percent, moe
  FROM dataset('commute.tdy.sql')
  WHERE lower(city) NOT LIKE '%government%' AND lower(city) NOT LIKE '%goverment%')
SELECT c.city, c.state, c.city_size, c.mode, c.n, c.percent, c.moe, st.state_abb, st.state_region
FROM c LEFT JOIN st ON st.state = c.state
