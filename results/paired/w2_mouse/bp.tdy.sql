CREATE TABLE bp (
  line_1 BIGINT NOT NULL OPTIONS(matches = 'line.1'),
  line_2 BIGINT NOT NULL OPTIONS(matches = 'line.2'),
  line_3 TEXT   NOT NULL OPTIONS(matches = 'line.3'),
  bp     DOUBLE
) WITH (files = 'raw/*.xlsx', sheet = 'Sheet1', plans = 'lock');
