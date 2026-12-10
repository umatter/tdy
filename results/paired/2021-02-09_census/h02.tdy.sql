-- Census table H-2 (share of aggregate income of each fifth and the top 5 percent), six workbooks.
-- Every member is read through a hand-written sidecar (gen_sidecars.py), as for H-1.
CREATE TABLE h02 (
  year            TEXT,
  number          BIGINT,
  income_quintile TEXT NOT NULL,
  income_share    DOUBLE
) WITH (files = 'raw_h02/*.xlsx', provenance = 'true');
