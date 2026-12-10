# Silent wrong value: a retracted `na_values` token keeps nulling a TEXT column

tdy 0.5.0 (`/home/umatter/tools/tdy/target/release/tdy`, as built on 2026-12-10). Found while
working this case; **no cell of this case's data is affected** (the columns concerned hold no
`NA`). It is a defect of `tdy fit`'s plan reuse, reproduced on a three-row file.

## What happens

A TEXT column declared `OPTIONS(na_values = 'NA')` is fitted; the option is then removed from
the target and `tdy fit` is run again. The fit says `fits (existing spec)` and keeps the old
plan, whose column still carries `na_values = ["NA"]`. `dataset()` then returns NULL where the
file says `NA`, with no refusal, review or note. The same declaration fitted with no earlier
plan returns `NA`. Both `plans = 'lock'` and `plans = 'sidecars'` do it.

## Reproduction (files in `repro_na_retraction/`)

```
printf 'country,code,n\nNamibia,NA,3\nNorway,NO,5\nNepal,NP,7\n' > data/c.csv

# t_lock.tdy.sql, first version
CREATE TABLE t_lock (
  country TEXT NOT NULL,
  code TEXT OPTIONS(na_values = 'NA'),
  n BIGINT
) WITH (files = 'data/c.csv', plans = 'lock');

$ tdy fit t_lock.tdy.sql        ->  data/c.csv  fits  country<-"country"  code<-"code"  n<-"n"
$ tdy query "SELECT * FROM dataset('t_lock.tdy.sql')"   ->  Namibia | (NULL) | 3     (as declared)

# now delete the option:   code TEXT,
$ tdy query ...                 ->  Error: ... the target declaration changed, so every member
                                    must be re-fitted — run `tdy fit`          (correct)
$ tdy fit t_lock.tdy.sql        ->  data/c.csv  fits  (existing spec)  country<-"country" ...
                                    (no note)
$ tdy query "SELECT * FROM dataset('t_lock.tdy.sql')"
| Namibia |      | 3 |          <-- the file says NA; the declaration no longer nulls it
| Norway  | NO   | 5 |
| Nepal   | NP   | 7 |

# the identical declaration under a new name (fresh.tdy.sql), never fitted before:
| Namibia | NA   | 3 |
```

## Reading

CLAUDE.md says a retraction is caught by re-planning a tool-written plan "that nulls a token
neither `sniff::NA_TOKENS` nor the column's declaration names". `NA` is in `NA_TOKENS`, so the
check passes it. But a TEXT column gets none of `NA_TOKENS` by default ("the only ones a TEXT
column gets" are the declared ones), so on a TEXT column a token from that list is exactly as
much a declared-only token as `.....` is. Not verified: whether the same holds for the other
`NA_TOKENS` spellings (`-`, `n/a`, `none`, ...) on a TEXT column — the code path suggests yes;
only `NA` was run. Not verified on a non-TEXT column (there the tokens are the default anyway).

How I met it: `surveys_new.tdy.sql` first declared `na_values = 'NA'` on `species_id` and `sex`
(TEXT); I removed both, refitted, got `fits (existing spec)`, and `surveys_new.tdy.lock` still
held `na_values = ["NA"]` for the two columns. The lock in this folder was then rewritten from
scratch (see LOG.md) so that it matches the declaration.
