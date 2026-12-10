# Candidate silent wrong value: an encoding guessed per file, recorded nowhere, that changes ASCII bytes

Table: `nobel_winner_all_pubs.csv` (59 cells: 4 `journal` in Medicine, 55 `affiliation` in Physics).
Caveat first: the raw bytes are themselves mojibake (repeatedly mis-encoded `ç`/`ü`/`ō`), so no decoding
yields the "true" text. The finding is not that tdy failed to recover it; it is that tdy returns
characters the file does not contain, drops an ASCII character the file does contain, and says nothing.

## What the raw file holds

`raw/Medicine publication record.csv`, laureate 30119, Paper ID 2019300277, column `Journal` (bytes):

    zeitschrift fu\xed\xeb\xed\x8b\xed\xab\xed_ ... \xed\xeb\xed\x8b\xed\xab\x8c_r krebsforschung

It ends in the ASCII bytes `_r krebsforschung`. The file is not valid UTF-8 (first bad byte at offset
3,809,538 of 6,205,439), and the sidecar/plan leaves `encoding` unset.

## What tdy returns

    zeitschrift fu溿寀戓傔溿寀戓惞溿寀戓孤溿寀戓_溿寀戓傔溿寀戓犬溿寀戓孤溿寀戓契r krebsforschung

The bytes were decoded as Shift_JIS. `\x8c_` (0x8C 0x5F) became the single character `契`, so the ASCII
underscore before `r` that is in the file is not in the value. In `Physics publication record.csv` the
same thing happens under a different guess: `k\xd5\xf3\xeb\xf3...\xeb\x8dchi university` is returned as
`k阵塍諍塍阵電諍…雿chi university`, which round-trips to the raw bytes only as GBK.

The published table carries the raw bytes through unchanged.

## What tdy said about it

Nothing:
- `tdy fit pubs.tdy.sql` printed `fits` for all three members, no note, no review (`fit_pubs_1.txt`).
- `pubs.tdy.lock`: the one plan the three members share has no `encoding` line and no note about encoding
  (`grep -c encoding pubs.tdy.lock` -> 0). Two members of one plan are decoded with two different
  encodings (Shift_JIS, GBK), chosen at query time, and nothing on disk records either.
- `tdy query` printed nothing on stderr.

## Minimal reproduction (`repro/`)

`repro/journal.csv` is the header, three ASCII rows and the one row above from the Medicine file (5 lines,
972 bytes). `repro/j.tdy.sql` declares two columns.

    cd repro
    tdy fit j.tdy.sql        # "journal.csv fits  laureate_id<-"Laureate ID"  journal<-"Journal"", no note
    tdy query "SELECT journal FROM dataset('j.tdy.sql')" --format csv
    # ... zeitschrift fu溿寀戓傔溿寀戓惞溿寀戓孤溿寀戓_溿寀戓傔溿寀戓犬溿寀戓孤溿寀戓契r krebsforschung
    rm journal.csv.tdy.toml j.tdy.lock      # the repro folder is kept without them

On this small file the sidecar `fit` writes does record `encoding = "shift_jis"`
(`repro/fitted_by_tdy.toml.txt`), still with no note and — under `tdy sniff --no-llm` — confidence 0.95.
On the full file the non-ASCII bytes lie beyond the sample, so `encoding` stays unset and the guess is made
at execution and recorded nowhere.

## What a person can do about it

A target has no encoding option. A hand-written sidecar can pin one: with `encoding = "windows-1252"` and
`method = "manual"` (`repro/pinned_encoding_manual_sidecar.toml.txt`, then `tdy validate journal.csv --stamp`)
the same query returns `zeitschrift fuíëí‹…Œ_r krebsforschung`: one character per
byte, the `_r` intact. That was tried on the reproduction only, not applied to the delivered table.
