-- country_name is not in the workbook: the script joined the R package countrycode's codelist
-- (iso2c -> country.name.en).  The lookup is restated here as a VALUES list; UK has no row
-- (iso2c is GB), so its name is NULL as in the published table.
WITH names(country, country_name) AS (VALUES
  ('AL','Albania'),('AT','Austria'),('BA','Bosnia & Herzegovina'),('BE','Belgium'),('BG','Bulgaria'),
  ('CY','Cyprus'),('CZ','Czechia'),('DE','Germany'),('DK','Denmark'),('EE','Estonia'),('EL','Greece'),
  ('ES','Spain'),('FI','Finland'),('FR','France'),('GE','Georgia'),('HR','Croatia'),('HU','Hungary'),
  ('IE','Ireland'),('IT','Italy'),('LT','Lithuania'),('LU','Luxembourg'),('LV','Latvia'),
  ('ME','Montenegro'),('MK','North Macedonia'),('MT','Malta'),('NL','Netherlands'),('NO','Norway'),
  ('PL','Poland'),('PT','Portugal'),('RO','Romania'),('RS','Serbia'),('SE','Sweden'),('SI','Slovenia'),
  ('SK','Slovakia'),('TR','Turkey'),('UA','Ukraine')),
e AS (
  SELECT country, trim(regexp_replace(replace(type, 'of which: ', ''), '^[0-9]\.', '')) AS type, year, gwh
  FROM dataset('electricity.tdy.sql')
  WHERE type <> 'of which :'
),
w AS (
  SELECT country, type,
         max(CASE WHEN year = 2016 THEN gwh END) AS "2016",
         max(CASE WHEN year = 2017 THEN gwh END) AS "2017",
         max(CASE WHEN year = 2018 THEN gwh END) AS "2018"
  FROM e GROUP BY country, type
)
SELECT w.country, n.country_name, w.type,
       CASE WHEN w.type = 'Pumped hydro power' THEN 'Level 2'
            WHEN w.type IN ('Total net production','Imports','Exports','Energy absorbed by pumping','Energy supplied') THEN 'Total'
            ELSE 'Level 1' END AS level,
       w."2016", w."2017", w."2018"
FROM w LEFT JOIN names n ON n.country = w.country
WHERE w.type NOT IN ('Total net production','Imports','Exports','Energy absorbed by pumping','Energy supplied')
ORDER BY w.country, w.type
