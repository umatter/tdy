CREATE TABLE temps (
  date        DATE,
  temperature DOUBLE OPTIONS(matches = 'maximum temperature (degC), minimum temperature (degC)'),
  site_number TEXT   OPTIONS(matches = 'site number'),
  site_name   TEXT   OPTIONS(matches = 'site name')
) WITH (files = 'raw/tmax.*.daily.csv, raw/tmin.*.daily.csv', provenance = 'true', plans = 'lock');
