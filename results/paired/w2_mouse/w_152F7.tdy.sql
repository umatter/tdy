CREATE TABLE w_152F7 (
  line   TEXT   OPTIONS(matches = '152F7.line'),
  tg     BIGINT OPTIONS(matches = '152F7.tg'),
  sex    BIGINT OPTIONS(matches = '152F7.sex'),
  age    BIGINT OPTIONS(matches = '152F7.age'),
  weight DOUBLE OPTIONS(matches = '152F7.weight'),
  cage   BIGINT OPTIONS(matches = '152F7.cage')
) WITH (files = 'raw/*.xlsx', sheet = 'Sheet2', plans = 'lock');
