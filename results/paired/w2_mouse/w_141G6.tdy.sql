CREATE TABLE w_141G6 (
  line   TEXT   OPTIONS(matches = '141G6.line'),
  tg     BIGINT OPTIONS(matches = '141G6.tg'),
  sex    BIGINT OPTIONS(matches = '141G6.sex'),
  age    BIGINT OPTIONS(matches = '141G6.age'),
  weight DOUBLE OPTIONS(matches = '141G6.weight'),
  cage   BIGINT OPTIONS(matches = '141G6.cage')
) WITH (files = 'raw/*.xlsx', sheet = 'Sheet2', plans = 'lock');
