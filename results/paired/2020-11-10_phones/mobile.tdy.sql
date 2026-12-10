-- Our World in Data: mobile subscriptions vs GDP per capita, one row per entity and year.
CREATE TABLE mobile (
  entity      TEXT   NOT NULL OPTIONS(matches = 'Entity'),
  code        TEXT            OPTIONS(matches = 'Code'),
  year        BIGINT NOT NULL OPTIONS(matches = 'Year'),
  total_pop   BIGINT          OPTIONS(matches = 'Total population (Gapminder)'),
  continent   TEXT            OPTIONS(matches = 'Continent'),
  gdp_per_cap DOUBLE          OPTIONS(matches = 'gdp_per_capita_ppp_constant_2011_international'),
  mobile_subs DOUBLE          OPTIONS(matches = 'Mobile cellular subscriptions (per 100 people)')
) WITH (files = 'raw/mobile-phone-subscriptions-vs-gdp-per-capita.csv', plans = 'lock');
