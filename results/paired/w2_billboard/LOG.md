# w2_billboard — tidy_data_python, `billboard_cleaned.csv`

tdy 0.5.0, binary `/home/umatter/tools/tdy/target/release/tdy`, repository HEAD 34c37a7 with
uncommitted changes in the working tree (the binary was not rebuilt by this case). Backend none.

Repository: `corpus/90_supplemental/tidy_data_python/source/`.

## Units

The six notebooks were searched for anything written to disk. There is exactly one write:
`molten_billboard.to_csv("data/billboard_cleaned.csv", index=False)` in
`1_column_headers_are_values.ipynb`. The cleaned tables made from `data/pew.sav` (notebook 1),
`data/tb.csv` (notebook 2) and `data/weather.txt` (notebook 3) exist only as notebook output,
never as a file, so they are **not units of this study** and were not worked. (Notebook 4 reads
`billboard_cleaned.csv` back and splits it into `songs`/`ranking` in memory only; notebook 6
uses `deaths.rds` and `icd-main.csv`, again nothing written.) `pew.sav` is SPSS and would not be
a tabular text file for tdy in any case.

## What the table means (from the notebook's code cells)

`data/billboard.csv`: 317 songs, one row each, with `x1st.week` … `x76th.week` holding the chart
rank in each week since the song entered. The notebook reads it as ISO-8859-1, keeps weeks 1–75
(`usecols` leaves out `x76th.week`), sets `year` to the year of `date.entered` (the file's own
`year` column is not read), keeps `year == 2000`, melts the weeks, drops missing ranks, makes
`week` the number in the header and `date = date.entered + (week - 1) weeks`.
Columns: `year, artist, time, track, date, week, rank`; 4,265 rows.

## Attempts

1. Target `billboard.tdy.sql`: `artist` (matches `artist.inverted`), `track`, `time`,
   `date_entered DATE` (matches `date.entered`), `week TEXT OPTIONS(from = 'header', keys = <the
   76 week headers>)`, `rank BIGINT OPTIONS(from = 'cells')`, `plans = 'lock'`. `tdy fit`: fits,
   no review, two notes:

   ```
   note: encoding guessed: this file is not valid UTF-8 and nothing in it names its encoding; it is read as iso-8859-2, chosen from its 1 non-ASCII byte(s) — if text reads wrong, set `encoding` in the sidecar
   note: not unpivoted, and in no declared column: "year", "genre", "date.peaked" — `week`'s `keys` does not list them (a key is matched as written)
   ```

   Query with `date_entered + (n - 1) * INTERVAL '7 days'`:
   `Error: Error during planning: Cannot coerce arithmetic expression Int64 * Interval(MonthDayNano) to valid types`
   (DataFusion, not tdy.)
2. `date_entered + 7 * (n - 1)`:
   `Error: Error during planning: Cannot coerce arithmetic expression Date32 + Int64 to valid types`
3. `make_interval(0, 0, n - 1)`: `Error during planning: Invalid function 'make_interval'.`
4. `CAST(date_entered + CAST(7 * (n - 1) || ' days' AS INTERVAL) AS DATE)`: runs. 4,265 rows
   against 4,265; 29,832 of 29,855 cells exact, 23 different:
   - 20 × `artist`: published `98¡`, tdy `98Ą` (the guessed encoding, see below)
   - 3 × `track`: published `Tricky Tricky ` (trailing space), tdy `Tricky Tricky`.
     Raw line 257 has `"Tricky Tricky "`: the published value is what the file holds.
5. `track TEXT NOT NULL OPTIONS(whitespace = 'keep')`. Refit, same notes, no review.
   29,835 exact, 20 different — only the `98¡`/`98Ą` cells. **This is the result by declaration
   and ordinary SQL alone.**
6. The encoding. The file has one non-ASCII byte, 0xA1 at offset 7614 (raw line 34, artist
   `98\xa1`). Nothing in the file names an encoding. tdy guessed iso-8859-2 (`Ą`) and said so in a
   note; the notebook declares iso-8859-1 (`¡`). The raw file supports neither reading over the
   other (the artist is "98 Degrees", so the byte is most likely Mac Roman `°` and *both* readings
   are wrong about the world — an inference, not something the file states). The encoding is a
   statement about the file that the person reading it makes, the notebook made it, and a target
   has no option to make it: tdy's own note says "set `encoding` in the sidecar". So:
   `tdy fit billboard.tdy.sql raw/billboard.csv` (writes `raw/billboard.csv.tdy.toml`), edited by
   hand: `encoding = "iso-8859-1"`, `method = "manual"`; `tdy validate raw/billboard.csv --stamp`;
   `tdy fit billboard.tdy.sql` → `fits (hand-written spec)`, no review. `plans = 'lock'` then held
   nothing ("plans: 0 member(s) share 0 plan(s), held in the lock") and was removed from the
   target. Result: 29,855 of 29,855 cells exact; sorted, the output file is byte-identical to the
   published one. `tdy check billboard.tdy.sql`: "`billboard` is ready to query."

Acceptances: none (no review was raised at any point).

## Cross-check against the raw file (independent of the published table)

Python over `raw/billboard.csv`: 317 rows × 76 week columns = 24,092 cells, 5,307 non-missing,
sum of ranks 270,935, none in `x76th.week`, 1,042 from songs whose `date.entered` is not in 2000.
`SELECT count(*), count(rank), sum(rank) … FROM dataset('billboard.tdy.sql')`: 24,092 / 5,307 /
270,935 / 0 / 1,042. 5,307 − 1,042 = 4,265.

## Where the work happened

- Declaration: header, wide layout (76 columns unpivoted to `week`/`rank`), `NA` as missing,
  DATE typing, trailing whitespace kept on `track`.
- Hand-written sidecar: the encoding only (`manual_sidecar: true`). Everything else in that
  sidecar is what `tdy fit` planned.
- SQL (9 lines): year from the date, filter to 2000, drop missing ranks and week 76, week number
  from the header text, date arithmetic, column order. Ordinary SQL; nothing structural.

## tdy behaviour worth recording

- **No silent wrong value.** The `Ą` was a wrong reading, but it carried a note naming the guess,
  the one byte it rested on and the remedy.
- The guess itself is poor: iso-8859-2 for one 0xA1 byte in an otherwise English ASCII file.
  windows-1252/iso-8859-1 would be the conventional fallback. No review is raised (iso-8859-2 is
  single-byte), so a `dataset()` query serves `98Ą` with only the fit-time note.
- **A target cannot declare an encoding.** The one cell kind that differed cost a hand-written
  sidecar; `WITH (encoding = '…')` would have kept this case declaration-only.
- **`tdy validate --stamp` deletes `[spec].notes` from the sidecar.** Reproduced twice: a note
  written by hand into the sidecar is printed by `tdy validate` (without `--stamp`), and gone from
  the file after `tdy validate --stamp`. The person's own record of why the sidecar was edited is
  lost without a word.
- Under a hand-written spec the pile report prints no notes at all: the "not unpivoted, and in no
  declared column: "year", "genre", "date.peaked"" note shown for the planned spec is no longer
  shown for the same reading once the sidecar is `manual`.
- `tdy fit T FILE` under `plans = 'lock'` writes a sidecar and says so clearly (the override
  note); that worked as documented.
- Date arithmetic in this DataFusion build is awkward (three refused spellings before
  `CAST(n || ' days' AS INTERVAL)`); not tdy's, but it cost three attempts.

## Not verified

- That iso-8859-1 is the *true* encoding of the raw file (see attempt 6).
- Nothing was run with `--frozen`; streaming vs. materialising executors were not compared.
