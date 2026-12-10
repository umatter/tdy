-- Vera Institute incarceration trends, one row per county, year and group: resident population aged 15 to 64.
-- The file has one column per group; `series` is that column's name.
CREATE TABLE population (
  yfips       BIGINT NOT NULL,
  year        BIGINT NOT NULL,
  state       TEXT   NOT NULL,
  county_name TEXT   NOT NULL,
  urbanicity  TEXT,
  region      TEXT,
  division    TEXT,
  commuting_zone BIGINT,
  metro_area  BIGINT,
  land_area   DOUBLE,
  series      TEXT   NOT NULL OPTIONS(from = 'header', keys = 'total_pop_15to64, female_pop_15to64, male_pop_15to64, asian_pop_15to64, black_pop_15to64, latino_pop_15to64, native_pop_15to64, other_pop_15to64, white_pop_15to64'),
  population DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw/incarceration_trends.csv', plans = 'lock');
