CREATE TABLE surveys_new (
  record_id       BIGINT NOT NULL,
  date            TEXT NOT NULL OPTIONS(matches = 'date (mm/dd/yyyy)'),
  plot_id         BIGINT NOT NULL,
  species_id      TEXT,
  sex             TEXT,
  hindfoot_length TEXT OPTIONS(na_values = 'NA'),
  weight          BIGINT OPTIONS(na_values = '9999')
) WITH (files = 'raw/surveys_new.csv', plans = 'lock');
