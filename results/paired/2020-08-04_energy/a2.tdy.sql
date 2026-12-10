CREATE TABLE a2 (
  type  TEXT NOT NULL OPTIONS(matches = 'col_3'),
  year  BIGINT NOT NULL OPTIONS(from = 'header'),
  gwh   DOUBLE OPTIONS(from = 'cells', na_values = ':')
) WITH (files = 'raw/*.xlsx', sheet = 'Table 1; Table A-M', plans = 'lock');
