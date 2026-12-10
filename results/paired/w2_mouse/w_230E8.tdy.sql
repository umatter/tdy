CREATE TABLE w_230E8 (
  line   TEXT   OPTIONS(matches = '230E8.line'),
  tg     BIGINT OPTIONS(matches = '230E8.tg'),
  sex    BIGINT OPTIONS(matches = '230E8.sex'),
  age    BIGINT OPTIONS(matches = '230E8.age'),
  weight DOUBLE OPTIONS(matches = '230E8.weight'),
  cage   BIGINT OPTIONS(matches = '230E8.cage')
) WITH (files = 'raw/*.xlsx', sheet = 'Sheet2', plans = 'lock');
