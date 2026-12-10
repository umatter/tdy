CREATE TABLE size (
  brewer_size      TEXT NOT NULL OPTIONS(matches = 'Barrels (31 gallons) (2)'),
  n_of_brewers     DOUBLE OPTIONS(matches = 'Number of Breweries (1)'),
  total_barrels    DOUBLE OPTIONS(matches = 'Total Barrels (3)'),
  taxable_removals DOUBLE OPTIONS(matches = 'Taxable Removals (4)'),
  total_shipped    TEXT   OPTIONS(matches = 'Total Shipped (Exported) (6)')
) WITH (files = 'raw/size/*.xlsx', provenance = 'true', plans = 'lock');
