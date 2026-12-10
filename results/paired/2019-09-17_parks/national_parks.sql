SELECT year_raw AS year, gnis_id, geometry, metadata, number_of_records, parkname, region, state,
       unit_code, unit_name, unit_type, visitors
FROM dataset('parks.tdy.sql')
