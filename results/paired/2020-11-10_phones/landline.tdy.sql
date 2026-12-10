-- Our World in Data: fixed telephone subscriptions vs GDP per capita, one row per entity and year.
CREATE TABLE landline (
  entity        TEXT   NOT NULL OPTIONS(matches = 'Entity'),
  code          TEXT            OPTIONS(matches = 'Code'),
  year          BIGINT NOT NULL OPTIONS(matches = 'Year'),
  total_pop     BIGINT          OPTIONS(matches = 'total_population_gapminder_hyde_un'),
  continent     TEXT            OPTIONS(matches = 'Continent'),
  gdp_per_cap   DOUBLE          OPTIONS(matches = 'gdp_per_capita_ppp_constant_2011_international'),
  landline_subs DOUBLE          OPTIONS(matches = 'Fixed telephone subscriptions (per 100 people)')
) WITH (files = 'raw/fixed-landline-telephone-subscriptions-vs-gdp-per-capita.csv', plans = 'lock');
