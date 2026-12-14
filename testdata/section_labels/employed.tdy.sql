-- Employment by industry and sex, out of exports that mostly print the table
-- once per sex, each under a row that holds nothing but the label. The `from`
-- option declares that reading: in a member with no `Sex` column, a row that
-- holds only its first cell and matches the pattern is not a record — it is
-- the value of `sex` for the rows under it. Nothing in such a file marks a
-- label as a label; the pattern does, which is why it is here, reviewed.
CREATE TABLE employed (
  sex        TEXT   NOT NULL OPTIONS(matches = 'Sex', from = 'section_labels',
                                     pattern = '^(TOTAL|Men|Women)$'),
  industry   TEXT   NOT NULL,
  employed   BIGINT NOT NULL,
  unemployed BIGINT
)
WITH (files = 'emp-*.csv, emp-*.xlsx');
