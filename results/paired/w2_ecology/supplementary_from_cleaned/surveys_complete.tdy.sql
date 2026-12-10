CREATE TABLE surveys_complete (
  species_id TEXT,
  plot_id    BIGINT NOT NULL,
  weight     BIGINT OPTIONS(na_values = 'NA')
) WITH (files = 'input/surveys_complete_77_89.csv', plans = 'lock');
