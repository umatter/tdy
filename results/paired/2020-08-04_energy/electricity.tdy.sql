-- Eurostat "Electricity Statistics, 2016-2018 (GWh)", Tables A..M of sheet 'Table 1; Table A-M':
-- one row per (statistic line, country, year).  Each member is a copy of the workbook whose
-- hand-written sidecar names one table's cell range (see gen_sidecars.py).
CREATE TABLE electricity (
  type    TEXT   NOT NULL,
  country TEXT   NOT NULL,
  year    BIGINT NOT NULL,
  gwh     DOUBLE OPTIONS(na_values = ':')
) WITH (files = 'raw/table_A/*.xlsx, raw/table_B/*.xlsx, raw/table_C/*.xlsx, raw/table_D/*.xlsx, raw/table_E/*.xlsx, raw/table_F/*.xlsx, raw/table_G/*.xlsx, raw/table_H/*.xlsx, raw/table_I/*.xlsx, raw/table_J/*.xlsx, raw/table_K/*.xlsx, raw/table_L/*.xlsx, raw/table_M/*.xlsx', sheet = 'Table 1; Table A-M');
