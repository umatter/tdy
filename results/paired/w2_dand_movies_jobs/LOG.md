# w2_dand_movies_jobs — log

tdy 0.5.0 (`target/release/tdy --version`), backend none. Source:
`corpus/04_pipeline_wrangling/dand_data_wrangling/source/`.

## Classification of candidates

### "2) Rotten Tomatoes Movie Score/"

| candidate | made by | from | class |
|---|---|---|---|
| `critics_audience_ratings.csv` | `… Critics and Audience Score.ipynb` | `rotten_tomatoes_best100movies.tsv` (4 columns) joined by position, after sorting both by title, to a frame scraped with BeautifulSoup from `rotten_tomatoes_html/*.html` (`title_aud`, `audience_score`, `audience_rating`) | unit for the 4 TSV columns; the 3 scraped columns OUT_OF_SCOPE (HTML) -> PARTIAL |
| `movies_review_text.csv` | `… Roger Ebert Reviews.ipynb` | 88 free-text files `ebert_reviews/*.txt` (downloaded by URL in the notebook), parsed as line 1 = title, line 2 = URL, rest = review | OUT_OF_SCOPE: not a tabular raw file |
| `movie_poster_urls.csv` | `… MediaWiki.ipynb` | a title list typed into the notebook, the MediaWiki API (`wptools`) and four hand-typed URLs; `bestofrt_posters/` holds only the downloaded images | OUT_OF_SCOPE: fetched from an API, not on disk |
| `full_movies_reviews.csv` | `… Joining all.ipynb` | `critics_audience_ratings.csv` outer-merged on `title` with `movies_review_text.csv`, inner-merged on `ranking` with `movie_poster_urls.csv`, `title_aud` and the poster `title` dropped | unit (a join of three tabular files on disk) |
| `final_dataframe.csv` | `Joining Local image URL.ipynb` | `full_movies_reviews.csv` inner-merged on `ranking` with `os.listdir('bestofrt_posters')` (column `url`; the notebook's rename to `local_url` was not assigned, so the file says `url`) | unit for the 9 columns of `full_movies_reviews.csv`; `url` OUT_OF_SCOPE (a directory listing, not a file) -> PARTIAL |

`Rotten Tomatoes Movies - WordCloud.ipynb` only reads `final_dataframe.csv`; it writes no table.

### "1) Armenian Online Job Posting/"

`1 - Armenian Online Job Posting.ipynb` reads `online-job-postings.csv` and cleans it in memory
(drops 11 columns, regex recodes of Term/StartDate/Duration, …, as `Assess.md` lists). The notebook
contains no `to_csv`/`to_excel`/`to_pickle`/`to_json`/`to_sql`/`to_parquet` call (grep over the
.ipynb: the only `to_*(` is `to_datetime(`), and the directory holds no cleaned file. **Not a unit**;
not worked. The raw file was not copied and tdy was not run on it.

## Raw copies

- `raw/critics/rotten_tomatoes_best100movies.tsv`
- `raw/join/{critics_audience_ratings,movies_review_text,movie_poster_urls}.csv` — the three files
  the join notebook reads. They are published tables themselves, but they are the *inputs* of
  `full_movies_reviews.csv`; that file is not in `raw/join/`.
- `raw/final/full_movies_reviews.csv` — the input of `final_dataframe.csv` (which is not copied).

## critics_audience_ratings.csv — attempt 1 (only)

Target `critics.tdy.sql` (4 columns, BIGINT/TEXT, NOT NULL, `plans = 'lock'`). `tdy fit`:
"raw/critics/rotten_tomatoes_best100movies.tsv fits", 1 of 1, no note, no review.
Query: select the four columns. Compare (4 of the published 7 columns): 100 rows both sides,
400 cells exact, 0 different. The three accented titles (Rashômon, L'Armée des ombres, Tôkyô
monogatari) are byte-equal. The file has no final newline; the last row is read.
Not reproduced: `title_aud`, `audience_score`, `audience_rating` (300 cells, HTML).
The script's join is by row position after sorting; row order is not compared, so nothing of that
join is tested here.

## full_movies_reviews.csv — attempt 1 (only)

Targets `ratings.tdy.sql`, `reviews.tdy.sql`, `posters.tdy.sql`, one file each. All three fit,
no note, no review. Query: FULL JOIN ratings/reviews on title, JOIN posters on ranking (as the
notebook merges). Compare: 100 rows both sides, 900 cells: 876 exact, 24 both missing (12 films
without an Ebert review x 2 columns), 0 different. The `review` cells are multi-line quoted text
with doubled quotes (2097 physical lines for 88 records); all 88 byte-equal.

## final_dataframe.csv — attempt 1 (only)

Target `full.tdy.sql` over `raw/final/full_movies_reviews.csv` (review_url/review nullable).
Fits, no note, no review. Query: the nine columns. Compare (9 of the published 10 columns):
100 rows, 900 cells: 876 exact, 24 both missing, 0 different.
Not reproduced: `url` (100 cells), `bestofrt_posters/` + a file name from `os.listdir`.
A target cannot list a directory; that is outside what tdy reads.

## Acceptances

None. No fit asked for a review.

## Observations on tdy

- Nothing wrong found. No silent wrong value; no `SILENT_WRONG.md`.
- `tdy fit` printed no note for any of the five files; `--json` notes were not inspected.

## Not verified

- Row order of any table (protocol: need not match).
- The out-of-scope columns and tables were not attempted in any form.
- Whether the HTML-scraped `audience_*` values match the HTML pages.
