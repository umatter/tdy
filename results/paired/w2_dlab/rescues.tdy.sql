-- London Fire Brigade animal rescue incidents (raw export lfd_raw.csv).
-- Only the columns the published animalRescue.csv is made from are declared.
-- pump_count and pump_hours_total are TEXT on purpose: the published table keeps the
-- source's literal "NULL" in them (the script nulls it only in the cost column).
CREATE TABLE rescues (
  incident_number   TEXT   NOT NULL OPTIONS(matches = 'IncidentNumber'),
  cal_year          BIGINT NOT NULL OPTIONS(matches = 'CalYear'),
  ward              TEXT            OPTIONS(matches = 'Ward'),
  borough           TEXT            OPTIONS(matches = 'Borough'),
  pump_count        TEXT            OPTIONS(matches = 'PumpCount'),
  pump_hours_total  TEXT            OPTIONS(matches = 'PumpHoursTotal'),
  animal_group      TEXT            OPTIONS(matches = 'AnimalGroupParent'),
  property_category TEXT            OPTIONS(matches = 'PropertyCategory'),
  service_category  TEXT            OPTIONS(matches = 'SpecialServiceTypeCategory'),
  incident_cost     BIGINT          OPTIONS(matches = 'IncidentNotionalCost(£)', na_values = 'NULL')
) WITH (files = 'raw/lfd_raw.csv', plans = 'lock');
