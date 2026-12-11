# Paired-files study — summary

Question: given the raw files and the cleaned table somebody else published from them, can the
table be declared in tdy (target DDL plus stock SQL) and come out identical? `PROTOCOL.md` is the
rule book; each case folder holds its declarations, SQL, log and `RESULT.json`. Every verdict
below was re-derived by `recheck_pairs.py` (first wave) and `recheck_wave2.py` (second wave),
which compare the saved outputs with the published files under one rule, and agreed with the
case's own comparison in every table.

The two waves ran on different builds and are not pooled.

## First wave — tdy 0.5.0, twelve tidytuesday weeks

38 published tables; 6 out of scope (PDF, HTML, or a raw file not on disk). Of the 32 in scope:

| outcome | tables | declaration + ordinary SQL | hand-written sidecar | structural SQL |
|---|---|---|---|---|
| identical | 22 | 15 | 5 | 2 |
| identical but for the source | 5 | 2 | 2 | 1 |
| partial | 5 | | | |
| failed | 0 | | | |

"Identical but for the source" means every remaining difference is a published error the raw
file contradicts, or a reader difference (CR LF inside a cell). So 27 of 32 tables are
reproduced, 17 of them by declaration and ordinary SQL alone.

## Second wave — commit 34c37a7 plus the header fix, six cases outside tidytuesday

Candidates were every pair in the corpus, outside tidytuesday, of a raw file and a cleaned table
published as a file. 17 tables were examined; 8 are out of scope (their input is an R package
dataset, an API, free-text files, random generation, or the 1977–1989 survey rows that are in no
raw file on disk). Of the 9 in scope:

| outcome | tables | declaration + ordinary SQL | hand-written sidecar | structural SQL |
|---|---|---|---|---|
| identical | 6 | 3 | 3 | 0 |
| identical but for the source | 1 | 1 | 0 | 0 |
| partial (every in-scope column identical) | 2 | 2 | 0 | 0 |
| failed | 0 | | | |

- The three sidecars: one for a text encoding (`billboard.csv`, one non-ASCII byte, guessed
  iso-8859-2 where the notebook says iso-8859-1; neither is provable), two for one file of JSON
  lines named `.txt` whose timestamps are in Twitter's layout.
- The one source difference: five rows of the published mouse table are in no cell of the raw
  workbook (planted outliers).
- The two partial tables lack columns scraped from HTML or listed from a directory.
- Three of the nine (`full_movies_reviews`, `final_dataframe`, and the join half of
  `twitter_archive_master`) read tidy CSVs the same repository published: they test reading and
  joining, not cleaning.
- Small sample, chosen by availability: nine tables from five repositories.

## Re-run on the build of 2026-12-11

`rerun.py` copies every case to a scratch directory, fits each recorded target again with its
recorded lock in place, runs each query, and the two recheck scripts compare the new outputs
with the published tables. Build: main at 7a47094 plus the two `format` options, release.

With the recorded declarations and sidecars unchanged:

- All 53 targets with a recorded lock fit. 14 acceptances (one in `commute`, 13 in `energy`)
  did not carry, because the wording of the magnitude review changed ("12.14× the pile's" is now
  "12.14× below the pile's"); the driver accepted those again, the judgement being the recorded
  one, and nothing else.
- 41 of 42 queries ran, and every one of their comparisons — 31 of the first wave's 32 tables,
  all 9 of the second wave's — comes out exactly as recorded.
- The one that stops is `nobel_winner_all_pubs`: two members now wait for a review of a guessed
  multi-byte encoding. That is the fix for the first silent wrong value doing its work.

With the options added since the waves, four cases need less than they did:

| table | recorded | now |
|---|---|---|
| `loans` | hand-written sidecar for `PCA_Report_FY18Q1.xls` | no sidecar (the header cut off by a blank row is found); identical |
| `nobel_winner_all_pubs` | 59 cells differ, an ASCII `_` lost in one | `encoding = 'windows-1252'` in the target, no review; the same 59 cells differ from a published file that is not valid UTF-8, and the `_` is kept |
| `billboard_cleaned` | sidecar for the encoding | `encoding = 'iso-8859-1'` in the target, no sidecar; identical |
| `Final Tweet Data`, `twitter_archive_master` | sidecar for the file's format and the timestamp's | `format = 'json'` on the target and `format = '%a %b %d %H:%M:%S %z %Y'` on the column, no sidecar; identical |

So on this build 27 of the first wave's 32 tables are still reproduced, 18 of them (was 17) by
declaration and ordinary SQL alone, and all seven reproduced tables of the second wave are (was
four of seven). The variants were run in scratch copies; the case folders keep the declarations
of the build they were worked on. The other sidecars and the structural SQL are for layouts no
option reaches yet (the list below).

## What the study found in tdy

Silent wrong values (a value the raw file contradicts, with no refusal, review or note):

1. A statistically guessed encoding, unrecorded and unmentioned; on a file that is ASCII but for
   corrupt bytes the guess was Shift_JIS and swallowed ASCII characters
   (`2019-05-14_nobel/SILENT_WRONG.md`). Fixed: recorded, noted, and a multi-byte guess waits for
   `--accept`.
2. A blank line inside a quoted cell split the file into tables; accepting the review dropped
   every record below (`2020-05-26_cocktails/SILENT_WRONG.md`). Fixed.
3. A retracted `na_values = 'NA'` on a TEXT column kept nulling after the refit
   (`w2_ecology/SILENT_WRONG.md`). Fixed.

Other defects fixed after the waves: a whitespace-only cell could not be kept
(`whitespace = 'keep'`); a header cut off by a blank row was missed over a first record with an
empty cell; a target `timezone = 'UTC'` conformed to nothing; dropped summary rows and skipped
leading rows were not shown in the fit report; two misleading messages.

Built since: `encoding`, a file `format` and a date `format` in a target (see the re-run above).

Not built, each of which cost a sidecar or structural SQL at least once:

- a column from the file name in a target; a header cell containing a comma in `matches`/`keys`;
- section-label rows as a column; a cell range or a multi-row header in a target;
- a short block beside a taller one is read to the sheet's height, as all-NULL rows, with no note;
- space-delimited quoted text (R's `write.table`) is not recognised;
- `tdy fit`'s gap for a frame the sniffer doubted does not say the frame was a low-confidence guess.

## Limits of the evidence

- Each case was worked by a model agent under the protocol, not by a person, and the agents read
  the published table while writing the declaration: the declarations are not blind. One case
  says so outright (`w2_dlab`: two columns declared TEXT because the published file keeps the
  string `NULL`).
- The published tables come from cleaning scripts that are themselves sometimes wrong; "raw file
  as referee" was applied by the agent and spot-checked, not audited cell by cell.
- The first wave is one source (tidytuesday) and the second is small.
