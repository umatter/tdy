CREATE TABLE premise (
  state   TEXT NOT NULL OPTIONS(matches = 'STATE, State'),
  year    TEXT NOT NULL OPTIONS(from = 'header', keys = '2008, 2009, 2010, 2011, 2012, 2013, 2014, 2015**, 2016**, 2017**, 2018**, 2019**'),
  barrels DOUBLE OPTIONS(from = 'cells')
) WITH (files = 'raw/*.xlsx', sheet = 'Tax Determined (Premise Use)', plans = 'lock');
