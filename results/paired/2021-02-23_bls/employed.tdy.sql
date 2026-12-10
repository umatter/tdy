-- BLS CPS table 17, one workbook per year: employed persons (thousands) by industry
-- (rows, in six sex/race sections under one-cell label rows) and occupation (eleven columns
-- under a three-row header: year / major occupation / minor occupation).
-- Each member's plan is a hand-written sidecar (see gen_sidecars.py): the planner does not
-- compose a multi-row header with a wide reading, and the header cells hold commas, which
-- `matches` and `keys` cannot spell. `occupation` is the joined header "year|major|minor".
CREATE TABLE employed (
  industry       TEXT,
  industry_total BIGINT,
  occupation     TEXT NOT NULL,
  employ_n       BIGINT
) WITH (files = 'raw/bls-*.xlsx', provenance = 'true');
