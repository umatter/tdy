# 2020-11-10 phones — log

Script `phones.R`: `mobile-phone-subscriptions-vs-gdp-per-capita.csv` -> `mobile.csv`,
`fixed-landline-telephone-subscriptions-vs-gdp-per-capita.csv` -> `landline.csv`. Each: rename
columns 4, 6, 7, keep `year >= 1990`, drop the file's own `Continent`, add `continent` from the R
package `countrycode` (entity name -> continent), keep rows where that is not NA.

`countrycode`'s table is not on disk. So the published `continent` column and the published row
filter (which entities countrycode recognises) cannot be reproduced; outcome PARTIAL for both.

All commands: `tdy --backend none …`, run in this folder.

## Attempt 1 (both tables) — GAP: a header cell containing a comma cannot be named in `matches`

Targets with `matches = 'GDP per capita, PPP (constant 2011 international $)'` and
`matches = 'Total population (Gapminder, HYDE & UN)'` (the file's own spellings).

```
raw/mobile-phone-subscriptions-vs-gdp-per-capita.csv GAP
    `gdp_per_cap` (DOUBLE): no column of this file binds
        looked for "gdp_per_cap", "GDP per capita", "PPP (constant 2011 international $)"
        the file has ["Entity", "Code", "Year", "Total population (Gapminder)", "Continent", "GDP per capita, PPP (constant 2011 international $)", "Mobile cellular subscriptions (per 100 people)"]
```
(landline: the same for `gdp_per_cap`, and `total_pop` "looked for "total_pop", "Total population (Gapminder", "HYDE & UN)"".)

`matches` is split at every comma. Tried in a scratch copy: wrapping the spelling in double quotes
(`"\"GDP per capita"`, `"PPP (…)\""` were looked for), a backslash before the comma (`"GDP per capita\\"`),
a doubled comma, and the spelling with the punctuation removed (`GDP per capita PPP constant 2011
international`) — none binds. What binds is the sanitized name `tdy draft` gives the column:
`matches = 'gdp_per_capita_ppp_constant_2011_international'`, `'total_population_gapminder_hyde_un'`.
(`tdy draft` itself writes `matches = 'GDP per capita, PPP (constant 2011 international $)'`; its
unedited draft fits only because the drafted column *name* binds.)

## Attempt 2 (both tables) — fits

```
raw/mobile-phone-subscriptions-vs-gdp-per-capita.csv fits      entity<-"Entity"  code<-"Code"  year<-"Year"  total_pop<-"Total population (Gapminder)"  continent<-"Continent"  gdp_per_cap<-"GDP per capita, PPP (constant 2011 international $)"  mobile_subs<-"Mobile cellular subscriptions (per 100 people)"
1 of 1 file(s) fit `mobile`.
```
(landline likewise.) No review, no acceptance.

First query attempt failed on the command line, not in tdy's reading: a SQL text that begins with a
`--` comment is taken as a flag (`error: unexpected argument '-- continent: …' found`). Run as
`tdy query -o mobile.out.csv -- "$(cat mobile.sql)"`.

SQL (`mobile.sql`, `landline.sql`): `year >= 1990`; continent substitute = the raw file's own
`Continent` (stated once per entity, on its 2015 row), joined back by entity, `North America` /
`South America` recoded to `Americas`, `Antarctica` dropped. This is a stand-in for countrycode, not
a reproduction of it.

## Compare (`*.compare.txt`)

| | mobile | landline |
|---|---|---|
| rows published / tdy | 6277 / 6354 | 6974 / 7084 |
| keys only in published | 28 (Syrian Arab Republic) | 28 (Syrian Arab Republic) |
| keys only in tdy | 105 (34 entities) | 138 (34 entities) |
| shared keys | 6249 | 6946 |
| code, total_pop, gdp_per_cap, subs on shared keys | 0 different | 0 different |
| continent on shared keys | 38 different | 31 different |

- Raw-supplied columns: every cell on the shared keys is equal (2 cells per table are "close":
  published `37.835947137877596` vs raw text `37.8359471378776` — tdy returns the raw text's value;
  the published one is readr's one-ULP-off parse).
- `continent` differences: Cyprus (published Asia, raw file Europe), Christmas Island (published
  Oceania, raw file Asia). Two classifications; countrycode's is not on disk.
- Keys only in published: `Syrian Arab Republic` (no `Continent` cell in the raw file; countrycode
  recognises the name). Keys only in tdy: entities the raw file gives a continent and countrycode
  evidently does not (Kosovo, Micronesia (country), Timor, Channel Islands, historical states, …).
