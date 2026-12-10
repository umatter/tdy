-- Vera Institute incarceration trends, one row per county, year and group: pretrial jail population.
-- The file has one column per group; `series` is that column's name.
CREATE TABLE pretrial (
  yfips       BIGINT NOT NULL,
  year        BIGINT NOT NULL,
  state       TEXT   NOT NULL,
  county_name TEXT   NOT NULL,
  urbanicity  TEXT,
  region      TEXT,
  division    TEXT,
  series      TEXT   NOT NULL OPTIONS(from = 'header', keys = 'total_jail_pretrial, female_jail_pretrial, male_jail_pretrial'),
  pretrial_population DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw/incarceration_trends.csv', plans = 'lock');
