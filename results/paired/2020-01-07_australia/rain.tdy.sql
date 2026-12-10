CREATE TABLE rain (
  station_code TEXT   NOT NULL OPTIONS(matches = 'Bureau of Meteorology station number'),
  year         BIGINT NOT NULL OPTIONS(matches = 'Year'),
  month        TEXT   NOT NULL OPTIONS(matches = 'Month'),
  day          TEXT   NOT NULL OPTIONS(matches = 'Day'),
  rainfall     DOUBLE OPTIONS(matches = 'Rainfall amount (millimetres)'),
  period       BIGINT OPTIONS(matches = 'Period over which rainfall was measured (days)'),
  quality      TEXT   OPTIONS(matches = 'Quality')
) WITH (files = 'raw/IDCJAC0009_*_Data.csv', plans = 'lock');
