-- Census table H-17 (households by total money income, race and Hispanic origin), one workbook,
-- twelve stacked sub-tables. Read through a hand-written sidecar (raw_h17/h17.xlsx.tdy.toml):
-- the header is in two rows with two 'Estimate' and two 'Margin of error (±)' cells, and the
-- bracket names hold commas, which a `keys` list cannot spell. Rows with only `year` filled are
-- race labels; number is in thousands of households.
CREATE TABLE h17 (
  year                TEXT,
  number              BIGINT,
  income_median       BIGINT,
  income_med_moe      BIGINT,
  income_mean         BIGINT,
  income_mean_moe     BIGINT,
  income_bracket      TEXT NOT NULL,
  income_distribution DOUBLE
) WITH (files = 'raw_h17/h17.xlsx', provenance = 'true');
