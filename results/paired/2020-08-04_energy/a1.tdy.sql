CREATE TABLE a1 (
  type  TEXT NOT NULL,
  year  BIGINT NOT NULL OPTIONS(from = 'header'),
  gwh   DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw/*.xlsx', sheet = 'Table 1; Table A-M', plans = 'lock');
