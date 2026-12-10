# w2_weratedogs — log

Source: `corpus/04_pipeline_wrangling/dand_data_wrangling/source/3) Project 4 - WeRateDogs Twitter/`,
notebook `wrangle_act.ipynb`. Binary `target/release/tdy` (reports 0.5.0, built 2026-12-10 12:53).
All commands `tdy --backend none …`, run in this folder.

## Units

| file | unit? | why |
|---|---|---|
| `Final Tweet Data.csv` | yes | `tweet_json.txt` (on disk) -> keep 5 fields, drop texts starting `RT`/`@`, add year/month/weekday/hour |
| `tweet_parsed_data.csv` | no | the notebook's cache of the same frame; byte-identical to `Final Tweet Data.csv` (`cmp`) |
| `Final Dog Data.csv` | yes | `twitter-archive-enhanced.csv` (rating < 50, `None` -> missing) inner-joined with `image_predictions.txt` (p1_conf >= 0.59, p1_dog), confidence rounded to 2 |
| `twitter_archive_master.csv` | yes | inner join of the two tables above; all three raw files |

`tweet_json.txt` was fetched from the Twitter API by the notebook, but the file is on disk and the
notebook reads it from disk when present, so nothing here needs the network. `image_predictions.txt`
likewise (downloaded once, on disk).

## Final Tweet Data.csv (target `tweets`)

1. Target as written, `created_at TIMESTAMP`, no sidecar. **GAP**: tdy does not read the file as JSON lines:
   ```
   raw/tweet_json.txt       GAP
       `id_str` (TEXT): no column of this file binds
           looked for "id_str"
           the file has ["col_1", "col_2", "col_3", "col_4", "col_5", "col_6", "col_7", "col_8", "col_9", "col_10", "col_11", "col_12", … 385 more]
   ```
   (the same for all five columns). `tdy sniff tweet_json.txt --no-llm` on a scratch copy:
   `warning: heuristics are only 25% confident …` then
   `Error: the inferred spec fails on tweet_json.txt: resolving output column `col_316`: the spec names `col_316`, but this file's rows yield 315 column(s). Two reads of the file disagreed about its width, which happens when the declared `quote` is not the character the file actually quotes with …`.
   The same bytes copied as `tweet_json.ndjson` sniff at 0.95 as `format = "json"`, `lines = true`.
   A target has no option that states the format. -> hand-written sidecar.
2. `raw/tweet_json.txt.tdy.toml`, `method = "manual"`: `format = "json"`, `lines = true`, five columns,
   `created_at` as `timestamp` with `format = "%a %b %d %H:%M:%S %z %Y"`, `full_text` with
   `keep_whitespace = true`; stamped with `tdy validate raw/tweet_json.txt --stamp`. Target
   `created_at TIMESTAMP WITH TIME ZONE`, `timezone = 'UTC'`.
   `CONTRADICTS … `created_at`: the target declares TIMESTAMP (offset UTC), the spec produces TIMESTAMP`
   (a `%z` format alone gives a zoneless column).
3. Sidecar `timezone = "UTC"`.
   `CONTRADICTS … `created_at`: the target declares TIMESTAMP (offset UTC), the spec produces TIMESTAMP (offset +00:00)`.
   The sidecar's `"UTC"` is normalised to `+00:00`, the target's `'UTC'` is not, so the same word on
   both sides does not conform.
4. Target `timezone = '+00:00'`. `fits (hand-written spec)`, lock written. No review, no acceptance.
   Query `final_tweet_data.sql` -> 2146 rows; compare: identical (19314 cells exact).

Side test (scratch, removed): under the `.ndjson` name and no sidecar, `fit` refuses the declared
timestamp: `row 1: cannot parse "Tue Aug 01 16:23:56 +0000 2017": timestamp does not match format "%Y-%m-%d %H:%M"`
(with `timezone = 'UTC'` and `'+00:00'` alike). Twitter's `created_at` layout is not among the formats
`fit` tries and a target cannot state a format; with `created_at TEXT` that file fits unaided. So the
sidecar is needed twice over: for the format of the file and for the format of the timestamp.

## Final Dog Data.csv (targets `archive`, `predictions`)

1. Both fit at the first try, no review. `name TEXT OPTIONS(na_values = 'None')`, ids as TEXT.
   Query `final_dog_data.sql` -> 805 rows; compare: identical (4637 exact, 193 both missing).

## twitter_archive_master.csv (all three targets)

1. Query `twitter_archive_master.sql` -> 774 rows; compare: identical (10650 exact, 186 both missing).

## Checks beyond the comparison

- `check_raw_readings.py`: `SELECT * FROM messy(...)` of the archive CSV and the predictions TSV
  (scratch copies, sniffed, no target) against Python's `csv`, cell by cell in file order. Archive:
  2356 rows, 39788 cells exact, 264 the same number in another spelling (`8.862663570751283e+17` ->
  `8.862663570751283e17`), none different; all 95 multi-line `text` cells and every 18-digit `tweet_id`
  exact. Predictions: 2075 rows, none different (bool and float spellings only).
- `check_json_reading.py`: the five columns of `dataset('tweets.tdy.sql')` against Python's `json`,
  2337 rows in file order, none different (95 texts hold a line break; `id` equals `id_str` in every record).
- No silent wrong value found.

Observed, not a defect of the result: the archive holds `rating_numerator = 007` (tweet
826598799820865537). `tdy sniff`/`draft` keep that column TEXT ("the leading zeros are part of the
value"); the target declares `BIGINT NOT NULL` and `fit` binds it with no note, reading 7 (as pandas
does). That tweet is not in either published table.
