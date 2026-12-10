-- Census table H-1 (income limits of each fifth, lower limit of the top 5 percent), six workbooks.
-- Every member is read through a hand-written sidecar (gen_sidecars.py): `tdy fit` finds no
-- header in these sheets. Rows with only `year` filled are section labels ('Current Dollars',
-- '2019 Dollars', a race); number is in thousands of households.
CREATE TABLE h01 (
  year            TEXT,
  number          BIGINT,
  income_quintile TEXT NOT NULL,
  income_dollars  DOUBLE
) WITH (files = 'raw_h01/*.xlsx', provenance = 'true');
