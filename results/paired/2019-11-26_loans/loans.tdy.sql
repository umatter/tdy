-- Quarterly "Default Recoveries by Private Collection Agency" reports, one workbook per quarter.
CREATE TABLE loans (
  agency_name        TEXT NOT NULL OPTIONS(matches = 'Agency Name'),
  starting           DOUBLE OPTIONS(matches = 'Starting, At Start of Quarter'),
  added              DOUBLE OPTIONS(matches = 'Added'),
  total              DOUBLE OPTIONS(matches = 'Total'),
  consolidation      DOUBLE OPTIONS(matches = 'Consolidation'),
  rehabilitation     DOUBLE OPTIONS(matches = 'Rehabilitation'),
  voluntary_payments DOUBLE OPTIONS(matches = 'Voluntary Payments'),
  wage_garnishments  DOUBLE OPTIONS(matches = 'Wage Garnishments')
) WITH (files = 'raw/*.xls, raw/*.xlsx', provenance = 'true', plans = 'lock');
