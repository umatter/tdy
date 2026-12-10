CREATE TABLE w_285E6 (
  line   TEXT   OPTIONS(matches = '285E6.line'),
  tg     BIGINT OPTIONS(matches = '285E6.tg'),
  sex    BIGINT OPTIONS(matches = '285E6.sex'),
  age    BIGINT OPTIONS(matches = '285E6.age'),
  weight DOUBLE OPTIONS(matches = '285E6.weight'),
  cage   BIGINT OPTIONS(matches = '285E6.cage')
) WITH (files = 'raw/*.xlsx', sheet = 'Sheet2', plans = 'lock');
