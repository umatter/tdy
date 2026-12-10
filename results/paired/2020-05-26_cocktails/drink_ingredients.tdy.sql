-- thecocktaildb drinks, one row per drink and ingredient slot (the file has one column per slot).
CREATE TABLE drink_ingredients (
  row_id        BIGINT NOT NULL OPTIONS(matches = 'col_1'),
  drink         TEXT   NOT NULL OPTIONS(matches = 'strDrink'),
  id_drink      BIGINT NOT NULL OPTIONS(matches = 'idDrink'),
  date_modified TIMESTAMP       OPTIONS(matches = 'dateModified'),
  alcoholic     TEXT            OPTIONS(matches = 'strAlcoholic'),
  category      TEXT            OPTIONS(matches = 'strCategory'),
  drink_thumb   TEXT            OPTIONS(matches = 'strDrinkThumb'),
  glass         TEXT            OPTIONS(matches = 'strGlass'),
  iba           TEXT            OPTIONS(matches = 'strIBA'),
  video         TEXT            OPTIONS(matches = 'strVideo'),
  slot          TEXT   NOT NULL OPTIONS(from = 'header', keys = 'strIngredient1, strIngredient2, strIngredient3, strIngredient4, strIngredient5, strIngredient6, strIngredient7, strIngredient8, strIngredient9, strIngredient10, strIngredient11, strIngredient12, strIngredient13, strIngredient14, strIngredient15'),
  ingredient    TEXT            OPTIONS(from = 'cells')
) WITH (files = 'raw/ingredients/all_drinks.csv', plans = 'lock');
