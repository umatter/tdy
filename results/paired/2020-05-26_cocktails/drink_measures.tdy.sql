-- thecocktaildb drinks, one row per drink and measure slot (the file has one column per slot).
CREATE TABLE drink_measures (
  row_id        BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  drink         TEXT   NOT NULL OPTIONS(matches = 'strDrink'),
  id_drink      BIGINT NOT NULL OPTIONS(matches = 'idDrink'),
  slot          TEXT   NOT NULL OPTIONS(from = 'header', keys = 'strMeasure1, strMeasure2, strMeasure3, strMeasure4, strMeasure5, strMeasure6, strMeasure7, strMeasure8, strMeasure9, strMeasure10, strMeasure11, strMeasure12, strMeasure13, strMeasure14, strMeasure15'),
  measure       TEXT            OPTIONS(from = 'cells')
) WITH (files = 'raw/measures/all_drinks.csv', plans = 'lock');
