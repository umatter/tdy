-- Vera Institute incarceration trends, one row per county, year and group: prison population.
-- The file has one column per group; `series` is that column's name.
CREATE TABLE prison_pop (
  yfips       BIGINT NOT NULL,
  year        BIGINT NOT NULL,
  state       TEXT   NOT NULL,
  county_name TEXT   NOT NULL,
  urbanicity  TEXT,
  region      TEXT,
  division    TEXT,
  series      TEXT   NOT NULL OPTIONS(from = 'header', keys = 'total_prison_pop, female_prison_pop, male_prison_pop, asian_prison_pop, black_prison_pop, latino_prison_pop, native_prison_pop, other_prison_pop, white_prison_pop'),
  prison_population DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw/incarceration_trends.csv', plans = 'lock');
