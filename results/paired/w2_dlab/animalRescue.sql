SELECT incident_number AS "IncidentNumber",
       cal_year AS "Year",
       replace(initcap(ward), '''S', '''s') AS "Ward",
       initcap(borough) AS "Borough",
       pump_count AS "PumpCount",
       pump_hours_total AS "PumpHoursTotal",
       CASE WHEN animal_group LIKE '%Unknown%' THEN 'Unknown'
            WHEN animal_group LIKE '%Budgie%' OR animal_group LIKE '%Pigeon%' THEN 'Bird'
            WHEN animal_group LIKE '%cat%' THEN 'Cat'
            WHEN animal_group LIKE '%Bull%' THEN 'Cow'
            ELSE animal_group END AS "Type",
       property_category AS "PropertyCategory",
       service_category AS "RescueType",
       incident_cost AS "RescueCost"
FROM dataset('rescues.tdy.sql')
WHERE borough IS NOT NULL
