CREATE TABLE parks (
  year_raw          TEXT   NOT NULL OPTIONS(matches = 'YearRaw'),
  gnis_id           TEXT   NOT NULL OPTIONS(matches = 'Gnis Id'),
  geometry          TEXT   OPTIONS(matches = 'Geometry'),
  metadata          TEXT   OPTIONS(matches = 'Metadata'),
  number_of_records BIGINT OPTIONS(matches = 'Number of Records'),
  parkname          TEXT   OPTIONS(matches = 'Parkname'),
  region            TEXT   OPTIONS(matches = 'Region'),
  state             TEXT   OPTIONS(matches = 'State'),
  unit_code         TEXT   OPTIONS(matches = 'Unit Code'),
  unit_name         TEXT   OPTIONS(matches = 'Unit Name'),
  unit_type         TEXT   OPTIONS(matches = 'Unit Type'),
  visitors          BIGINT OPTIONS(matches = 'Visitors')
) WITH (files = 'raw/*.csv', plans = 'lock');
