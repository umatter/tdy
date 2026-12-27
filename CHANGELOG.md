# Changelog

Notable changes to `tdy` and `tdy-tui`. The two crates are versioned together.

## Unreleased

### Fixed

- **`row` on a column that is not `from = 'header'` is refused once.** The
  refusal was followed by a second line, "every from = 'header' column () is
  TEXT with no keys", about a list of columns that was empty: the checks over
  the header columns ran whenever any column carried a `row`. They now run
  only when a `from = 'header'` column does. Targets that parsed before parse
  as they did.

## 0.6.0 — 2026-12-25

Found by reproducing published cleaned tables from their raw files
(`results/paired/`): 32 tables from twelve tidytuesday weeks, each declared
as a target plus SQL and compared with the published CSV.

### What you will notice upgrading from 0.5.0

- **Some members that fit will wait for `--accept`.** A text file that is not
  valid UTF-8 and is read under a guessed multi-byte encoding (Shift_JIS,
  GBK, Big5, …) is now a review reason, and tdy's own plans that left
  `encoding` unset on such a file are planned again at the next `tdy fit`. A
  guessed single-byte encoding gets a note. `WITH (encoding = '…')` in the
  target says it once for the pile.
- **A query returns the same rows and the same float sums on every run.**
  Queries run in one partition. No cost was measured on filters and
  aggregates; a join producing 120M rows took 19% longer.
- **A list item that begins with `"` is a quoted item.** One written that way
  before this release was matched with its quotes, and the target's
  fingerprint changes with it.
- **Sidecars that use the new steps are not read by 0.5.0 or earlier**: an
  `unpivot` with `levels`, and `section_labels`.
- **The `tdy fit` report prints more notes** (rows skipped above a header, a
  dropped trailing summary row, which way a unit is off).
- **The `anthropic` backend's request changed** and the inference prompt is
  `infer-v10`. It has not been run against the Anthropic API.

### Fixed — silent wrong values

- **A guessed text encoding is now recorded and said, and a multi-byte guess
  waits for `--accept`.** A file that is not valid UTF-8 and names no
  encoding is read under a statistical guess. Nothing mentioned it, and when
  the sampled head and tail were ASCII the guess was not even written down:
  every query guessed again from the whole file. A CSV that is ASCII apart
  from a few corrupt bytes was read as Shift_JIS that way, under which
  `\x8c_r` is one kanji and an `r` — the underscore in the file was not in
  the value, and `tdy fit` said `fits`. Now the guess is made from the whole
  file when the plan is written and stored as `encoding`; the member carries
  a note naming it and how many non-ASCII bytes it rests on; and a legacy
  multi-byte encoding (Shift_JIS, EUC-JP, ISO-2022-JP, GBK, gb18030, Big5,
  EUC-KR), under which a wrong guess changes bytes that were ASCII, is a
  review reason — also in a hand-written sidecar — and caps `tdy sniff`'s
  confidence at 0.50. A single-byte guess (windows-1252) gets the note and no
  review. tdy's own plans that left `encoding` unset on such a file are
  planned again at the next `tdy fit`. Not changed: `--quick`, which reads no
  further than the sample and says so, and a hand-written sidecar that leaves
  `encoding` unset, which is still guessed at each query.
- **A blank line inside a quoted cell no longer splits a file into tables.**
  The blank-row split read physical lines, so an empty line in a multi-line
  quoted cell ended the table there. The member waited for `--accept` over
  "a run of 339 line(s) … was not read", and accepting dropped every record
  below it. The split now keeps quote state (under the delimiter the start
  of the file uses most) and such a line is part of its cell.
- **A retracted `na_values` token on a `TEXT` column is read as a value
  again.** With `na_values = 'NA'` removed from a `TEXT` column, `tdy fit`
  said `fits (existing spec)` and queries kept returning NULL where the file
  says `NA`. The check that plans a member again after a retraction took
  `NA` for part of the built-in vocabulary, which a text column does not
  read; there, every nulled token now has to be declared, or the member is
  planned again.

### Fixed

- **The `anthropic` backend works with the current models.** Its request
  forced the model to call one tool, which Claude Opus 5.5, Sonnet 5.5 and the
  Fable models refuse with a 400, so `tdy sniff --backend anthropic --model
  claude-opus-5-5` failed before the model read anything. The request now
  leaves the choice to the model and the prompt tells it to call the tool; a
  spec the model writes as text is checked like any other where a missing
  tool call used to end the run. The inference prompt is `infer-v10`. The
  default model is unchanged (`claude-opus-5`).
- **A query gives the same rows and the same sums on every run.** Queries ran
  in one partition per core. Above a scan that is a repartition whose
  branches are merged as they finish, so a `WHERE` over a `dataset()` of
  several members, or over a file longer than one batch, returned its rows in
  a different order from run to run, and a filtered `LIMIT` kept different
  rows. A `sum` or `avg` over a float column added its partial sums in that
  order too and differed in its last digits (`1499961.3012959994` and
  `…997` for one column of a 3M-row file); sums of integers and decimals
  were exact and unaffected. Queries now run in a single partition. Parsing
  was never parallel and is most of a query, so the cost is small: none
  measured on filters and aggregates, 19% on a join producing 120M rows. Not
  covered: a `UNION ALL` of several scans, whose branches still arrive in no
  fixed order.
- **The last rows of a table no longer pass as a header over nothing.** The
  search for a wide table's header tried each leading row, and a row with no
  record under it passed every check on the values, there being none. When
  the real header failed (one value that does not type), such a row could
  stand alone: the member was an empty table, waiting for `--accept` over
  "3 of the 4 row(s) above the header on row 5 … are not read" where it
  should have named the value. A header with nothing under it is now taken
  only when no other row could be the header.
- **A target's `timezone` may be spelled `'UTC'`, `'Z'` or `'-0500'`.** It
  was stored as written while every spec produces `+00:00`, so such a target
  conformed to nothing (`the target declares TIMESTAMP (offset UTC), the spec
  produces TIMESTAMP (offset +00:00)`).
- **A header cut off by a blank row is found over a first record with an
  empty cell.** The header was matched to the table below it by the width of
  that table's first row, so one missing value in the first record left the
  block headerless (`col_1 … col_8`) and the workbook refused, while a
  neighbour laid out identically fit. The header is now also adopted when it
  is as wide as the block's widest row.

### Added

- **The cells of each table on a sheet can be declared: `WITH (ranges =
  'C46:R61, C80:R95')`.** Tables side by side, or among tables that are
  something else, could only be read through a hand-written sidecar, and a
  sidecar holds one range: the study's energy workbook, thirteen tables on
  one sheet, needed thirteen copies of the file. Each range is now a member
  (`book.xlsx#1`, `#2`, …) with its own plan; one range leaves the file a
  plain member. The declaration takes the place of the split at blank rows,
  and under `header_rows` the header is the first rows of the range. A range
  does not grow with its table, so two or more filled cells directly beside
  one put the member up for review, and the first member of a sheet names the
  other rows that hold two or more cells. Refused: ranges that share a cell,
  a range with nothing in it, and a workbook with several sheets where the
  target names none. Enforced against every member's spec and part of the
  lock's fingerprint; tdy's own plans are made again when it changes. With
  `header_rows` and a key per row, the energy workbook is read with no
  sidecar, and both published tables come out equal. `tdy profile` gains
  `--range`.
- **A header in several rows can be declared: `WITH (header_rows = 'N')`,
  and a key per row with `OPTIONS(from = 'header', row = 'k')`.** A table
  whose header is a year merged over its quarters needed a hand-written
  sidecar: the planner promoted one header row, and a wide reading had one
  key. `header_rows` (2 to 8) says how many rows the header of every
  delimited or workbook member spans; `tdy fit` finds them among the file's
  first 64 rows as the rows whose cells, joined top to bottom, spell the
  declared columns, and names each column by that joined text (`2021 Q1`).
  Under it, several columns may be `from = 'header'`, each reading one row of
  the header, and the planner's `unpivot` reads each key from that row's own
  cell (the new `levels` field of the sidecar's `unpivot`), never by
  splitting the joined name. A typed or listed row says which columns are
  unpivoted; a `TEXT` row beside it takes what its cells hold, NULL for an
  empty one where the column allows it. Refused: a member with another
  header height (the refusal names the nearest rows, or says the header is
  one row), two columns that are the same key in every declared row, and an
  empty header cell under a `NOT NULL` key. `header_rows` is enforced against
  every member's spec, and both options are part of the lock's fingerprint;
  tdy's own plans are made again when one changes. A hand-written `unpivot` by
  header row waits for `--accept` even under the declaration. Two tables
  stacked in one file, each under the declared header, are two members.
  With `from = 'section_labels'` beside it, the study's BLS workbooks
  (a three-row header over six sections) are read with no sidecar. A sidecar
  with `levels` is not read by tdy 0.5.0 or earlier.
- **A plan that reads trailing one-cell rows as records says so under an
  `unpivot` and under section labels too.** The note ("one-cell rows at the
  end are read as data") was held back for any plan that unpivots, and the
  label rows of a sectioned table counted against it; a source line under
  such a table was read as a record with no word. The note now also names the
  declaration that cuts such rows (`NOT NULL` on a number or date column they
  leave empty).
- **A table printed in sections can be declared: `OPTIONS(from =
  'section_labels')`.** Official statistics print one table once per group,
  each under a row that holds only the group's name (`Men`, then the
  industries; `Women`, then the industries again). Read as it stands, the
  label is a record of nulls and the rows under it do not say whose they are;
  two tables of the study needed window functions over `_row` for it. A
  target column declared this way is, in a member that has no column by that
  name, read from those rows: `tdy fit` plans a new `section_labels` step
  that removes each label row and writes its text beside every row down to
  the next label. With `pattern = '…'` only a matching row is a label (the
  value is the capture group), the member joins with a note listing the
  labels, and nobody is asked; without one the member waits for `--accept`,
  since nothing in a file marks a one-cell row as a label rather than a
  record whose values are missing. Refused: two labels with no record
  between them (sections inside sections), a member with no label (unless
  `if_missing = 'null'`), rows above the first label under `NOT NULL`. A
  member that holds the column binds it by name as before. Under the
  declaration a file is not split into several tables at its blank lines, and
  a header under a title block is searched for as it is for a wide reading.
  The declaration is enforced by `tdy check`, is part of the lock's
  fingerprint, and tdy's own plans are made again when it changes. The step
  can be written by hand in any sidecar (`op = "section_labels"`, `column`,
  `into`, optional `pattern`); in a pile it then waits for `--accept` unless
  the target declares it. Not read: nested sections, and labels in a column
  other than the first (a sidecar can name another). A sidecar holding the
  step is not read by tdy 0.5.0 or earlier.

- **A list item may hold a comma: `matches = '"Sales, net", Umsatz'`.**
  `matches`, `keys`, `na_values`, `files` and `exclude` are comma-separated
  lists, so a header cell that itself holds a comma could not be named; four
  tables of the study needed the sanitized spelling or a sidecar for it. An
  item that begins with `"` is now read as a CSV field is: whole, kept as
  written, with `""` for a quote inside it. A quote that is not closed, or
  text after the closing quote, is refused when the target is read. A `"`
  elsewhere in an item is an ordinary character, as before. `tdy draft`
  writes such a spelling quoted (it wrote two wrong spellings before) and
  doubles an apostrophe, and the workbench's "add this spelling" remedy no
  longer refuses a header with a comma. **Changed:** a list item written
  with a leading `"` before this release was matched with its quotes; it is
  now a quoted item, and the target's fingerprint changes with it.

- **A target column can be the member's name: `OPTIONS(from = 'file_name' |
  'file_stem' | 'sheet', pattern = '…')`.** The year an export covers is
  often only in its file name, and until now that took `_member` and string
  functions in SQL, or a hand-written `source_name` sidecar per file. Declared,
  `tdy fit` writes that transform itself: the value is the name, or what the
  pattern's capture group takes from it, read as the column's declared type,
  with a note and no review. A member whose name the pattern does not match,
  takes nothing from, or gives a value of another type is refused, as is a
  file that holds a column by that name. Refused in the target: `pattern`
  without `from`, a pattern with two capture groups, `matches`, `pointer`,
  `if_missing`, `epoch`, `na_values` or `whitespace` beside it, and a target
  with no column the files hold. Enforced against every member's spec, part
  of the lock's fingerprint, and tdy's own plans are made again when it is
  changed or removed. Such a column is left out of the magnitude check. A
  member planned this way is not streamed. In `--json`, such a binding
  carries `from_name`.
- **A target can declare what its text files are read as: `WITH (encoding =
  'windows-1252')`.** A text file that is not valid UTF-8 was read under a
  statistical guess, per file, and the only way to say otherwise was a
  hand-written sidecar per file. Declared, the guess is not made: every text
  member that does not state its own encoding is read as declared, with no
  note and no review (a multi-byte encoding included — the reviewed
  `.tdy.sql` is the claim). A member that is valid UTF-8 with non-ASCII
  characters, or UTF-16, states its encoding and keeps it, with a note the
  fit report shows, so a pile that moved to UTF-8 one year reads under one
  declaration. A member whose bytes are not text in the declared encoding is
  refused, naming the byte, where a query would have written U+FFFD and gone
  on; `encoding = 'utf-8'` therefore means "never guess". The option says
  nothing about workbooks or JSON, is stored under the encoding's one name
  (`'latin1'` is `windows-1252`), refuses UTF-16 and unknown labels, is
  enforced by conformance (a sidecar with `encoding` unset or another legacy
  encoding CONTRADICTS), and is part of the lock's fingerprint when set.
  Declaring, changing or removing it plans tdy's own members again. Never
  inferred; `tdy draft` does not write it.
- **A target can declare what its files are: `WITH (format = 'json')` or
  `'delimited'`.** What a file is was read off its name, so `tweet_json.txt`
  — one JSON record per line — was a delimited file of 397 columns, and only
  a hand-written sidecar said otherwise. Declared, every member that is not a
  workbook is read as that, whatever its name ends in; whether a JSON file is
  one document or one record per line is still read from the file, and a
  declared JSON file is never split at blank lines. A member that is not what
  the declaration says is refused, not read by its name. A workbook is still
  known by its name and the option says nothing about it. Enforced by
  conformance (a spec reading the file as the other kind CONTRADICTS), part
  of the lock's fingerprint when set, and tdy's own plans are made again when
  it is declared, changed or removed. `'ndjson'`, `'csv'` and anything else
  are refused. Never inferred; `tdy draft` does not write it.
- **`OPTIONS(format = '…')` on a `DATE` or `TIMESTAMP` target column names
  the layout its values are written in.** `tdy fit` tries a fixed list of
  date layouts, and `Tue Aug 01 16:23:56 +0000 2017` is not on it; a sidecar
  could name a strftime format and a target could not. Declared — the option
  repeats for a column written several ways — the listed layouts are the
  only readings tried for that column, with a note and no review; two that
  read a value as two dates are an ambiguity `date_order` settles, as for the
  built-in ones; a column they do not read is a gap that names a built-in
  layout that would. The declaration is checked when the target is parsed, by
  writing one instant with the layout and reading it back with the executor:
  refused are a layout that does not read a date or a timestamp (`'%Y'`), an
  unknown specifier, `%s` (that is `epoch`), `%Z` (a zone's name, which tdy
  does not resolve), `%z` on anything but `TIMESTAMP WITH TIME ZONE`, `%y`
  without `year_pivot`, `year_pivot` beside layouts with no `%y`, and
  `format` beside `epoch`. Enforced by conformance (a column read with a
  layout the target does not list CONTRADICTS), part of the lock's
  fingerprint, and a plan made under a layout since retracted is made again.
  A date column no layout reads now says that the list is fixed and names the
  option.
- **`OPTIONS(whitespace = 'keep')` on a `TEXT` target column reads its cells
  exactly as written.** Every cell is trimmed before anything else and a cell
  that is then empty is NULL; nothing could turn that off, and a column whose
  line breaks or padding are content lost them (123 measures holding only a
  line break were read as missing in the study). Declared, nothing in that
  column is trimmed and a whitespace-only cell is a value; an empty cell is
  still NULL. Never inferred, refused off a `TEXT` column, enforced in both
  directions (a sidecar that trims a declared column, or keeps whitespace in
  an undeclared one, CONTRADICTS; tdy's own plans are planned again), and
  part of the lock's fingerprint when set. In a sidecar it is
  `keep_whitespace = true` in the column's `parse`, on `utf8` columns only
  and not beside `strip`.

### Changed

- The `tdy fit` report now shows the frame's note that rows above the header
  are not read (`skipped 5 leading row(s) before the header`). A title block
  is usually only that, but a label row cut with it is information the
  reading no longer has, and the report said nothing.
- The `tdy fit` report now shows the note `dropped a trailing summary row`
  under a member whose frame cut a `Total` line. The note was written to the
  spec and never printed.
- The unit check says which way a member is off: "(median 54) is 12.14×
  below the pile's (median 655.5)", where it said "is 12.14× the pile's".
- The note for notes cut under a table no longer says the first cut cell
  "cannot be read as the column it sits in" — under a `TEXT` first column it
  can, and what failed was another column of that row.

## 0.5.0 — 2026-12-08

### Security

- **calamine 0.40 and serde_json 1.0.157, for three RustSec advisories.**
  A crafted `.xls`, `.xlsb` or `.ods` could make calamine's parsers panic or
  allocate without bound (RUSTSEC-2026-0628, fixed in 0.39). serde_json's two
  (RUSTSEC-2026-0649, -0650) concern `RawValue`, which tdy does not use.

### Added

- **A target can declare a wide reading, and `tdy fit` then plans the
  unpivot.** `OPTIONS(from = 'header')` on one column and `OPTIONS(from =
  'cells')` on another say that in a member with neither column by name, the
  header cells are the first column's values and the cells under them the
  second's (`Kanton;2021;2022` under `canton, year, amount`). The unpivoted
  columns are the unclaimed header cells that read as the key's type, or those
  `keys = '…'` lists (required on a `TEXT` key); two cells that are one key,
  fewer than two key columns, and a cell that does not read as the value's type
  are refused, each named. Columns left out are named in a note under the
  member. A member that has the columns by name is read as before. Both options
  are part of the lock's fingerprint. Undeclared, the planner never unpivots,
  and the gap for the missing column names the option when two or more header
  cells read as its type. `tdy draft` notes files laid out this way and the
  declaration that would read them long; it does not write it.
- Under a declared wide reading, a header of values the sniffer read as data
  is searched for: each leading row that spells a declared column and holds
  two or more keys is tried as the header, and one stands only if it is the
  only one whose whole plan passes. That reads a row of dates over numbers and
  a year header under a title block. Rows above the found header that hold two
  or more fields make the member wait for `--accept`; two rows that both read
  as the header are refused, naming them. In a file split at blank rows, a
  year header cut off from its table by a blank row is adopted by that block.
- **`WITH (sheet = '<name>')` on a target names the one sheet a workbook is
  read from.** No other sheet is a candidate, so a workbook whose sheets each
  hold the declared table (one per measure, say) is read through the one
  declared instead of being expanded into a member per sheet or refused. The
  name is matched as written; a workbook without that sheet is refused,
  listing the sheets it has, and a member that is not a workbook is
  unaffected. The declaration is enforced — a sidecar reading another sheet
  CONTRADICTS — and is part of the lock's fingerprint.
- A workbook with several sheets whose one table needs a ruling is no longer
  refused. When no sheet fits outright and exactly one holds a table that
  passes the gates with a question (a recap or a second table beside it that
  is not read, or several stacked tables), that sheet is read under a target
  that binds by name; the member names the sheet in a note and waits for
  `--accept`. Two or more such sheets are still refused, and the refusal now
  names them and the `sheet` option that settles it.
- Notes directly under a table, with no blank row between, no longer refuse
  the file. When a plan fails only on values that do not read as their
  column, `tdy fit` looks at the rows that end the table: a run of rows
  holding one cell each, under a table of two columns or more, is cut from
  the first one the plan cannot read, if the whole plan then passes
  (`Sources: …` under a column of integers). The member says so in a note
  quoting the first line cut, and the spec carries the `skip_rows` tail. A
  last row that holds only a key that does read stays a row, and a file that
  fits as it stands is never cut — notes under a `TEXT` column are still read
  as rows.
- Those rows are now named. When a plan that passed reads a run of one-cell
  rows at the end of a table as records — each in a column read as text, or
  not read, and with no such row further up the table — the member carries a
  note quoting the first of them and the `skip_rows` tail that would cut
  them. Nothing is cut and nothing waits: the rows read, and only a person
  can say they are not data.
- **`OPTIONS(na_values = '....., x')` on a target column declares what its
  sources write for "no value".** Each listed cell is read as NULL (matched
  trimmed, in any case), in addition to the vocabulary every typed column
  already reads so; on a `TEXT` column, which has none, the listed cells are
  the only ones nulled. Under a declared wide reading it goes on the
  `from = 'cells'` column. It is never inferred: undeclared, `.....` under a
  number is a value that does not read and the member is refused. Refused on
  a `NOT NULL` column and on the `from = 'header'` column. The declaration is
  enforced — a sidecar that reads the column without a listed token
  CONTRADICTS, and tdy's own plans are re-planned, also when a token is
  retracted — and is part of the lock's fingerprint. A gap for a cell that
  holds no digit and no letter names the option when declaring it would make
  the column read.
- A declared wide reading is enforced: a sidecar whose `unpivot` takes a
  column the declaration does not make a key CONTRADICTS, and tdy's own
  unpivot plans are re-planned at every `tdy fit`, so an edit to `keys` takes
  effect.
- `--json`: a binding made by an `unpivot` carries `unpivot: "header"` or
  `"cells"`; its `source` is a description, not a header cell.

### Changed

- **An `unpivot` in a member's sidecar now waits for `--accept`** unless the
  target declares the wide reading for the two columns it makes — the value
  column's name is nowhere in such a file, so what its cells are is the spec's
  claim. A pile with a hand-written unpivot sidecar that joined without review
  will ask once at its next `tdy fit`, as hand-written `epoch` sidecars did in
  0.4.0. `messy()` queries are unaffected.
- **The minimum supported Rust is 1.89** (was 1.88): the patched calamine
  requires it.

## 0.4.1 — 2026-12-01

### Security

- **Dependencies upgraded for 21 RustSec advisories.** The one that concerns
  what tdy reads: a malformed `.xls` could make calamine's OLE2 parser panic
  or allocate without bound (RUSTSEC-2026-0436), fixed by calamine 0.38. With
  it come zip 9 and quick-xml 0.42, and the lockfile moves rustls,
  rustls-webpki, webpki-roots, tokio, zstd and url past theirs. Nothing in
  tdy's behaviour changes. `cargo install tdy` resolves dependencies afresh,
  so an install of 0.4.0 made today already had the newer rustls, tokio, zstd
  and url; calamine and zip were held back by 0.4.0's own requirements.
- Four advisories stay, each ignored in `deny.toml` with its reason: chrono,
  chrono-tz and humantime are declared unmaintained with no upgrade to move
  to, and thrift's is in a protocol Parquet does not use.

### Changed

- **`tdy ui` without `tdy-tui` names the install that exists.** The message
  said `cargo install tdy-tui` would work "once it is published"; it is, and
  has been since 0.1.0.

- **A member the magnitude check cannot judge says so.** The check compares
  a member's typical value with the pile's only from five values in the
  member and three members carrying the column; below that it abstained in
  silence, so in a pile of four-row monthly files a month in cents beside
  months in francs joined with nothing said. `tdy fit` now notes, under every
  member of a pile of two or more it could not check, which column and why
  (`unit not checked: ...`). Nothing waits on a person: four values cannot
  say which unit a file is in. A lone file has no pile and is not named.

## 0.4.0 — 2026-10-03

### What you will notice upgrading from 0.3.1

- **Nothing changes unless you ask or your data needs it.** A target that does
  not declare `plans = 'lock'` writes and reads exactly the lock it did, and a
  sidecar written by 0.3.1 stays fresh.
- **JSON numbers are read from their written digits.** An identifier or amount
  past a double's precision now arrives as written; a 17-significant-digit
  double is parsed correctly rounded, so the last digit of some float values
  moves toward the right answer; a float outside a double's range (`1e400`) is
  refused naming the row, in JSON and in CSV, where it used to read as `inf`.
- **A sniffed column is no longer typed `float64` when a value in it is more
  than a double holds**, so `sniff` and `draft` may now say `decimal` or `text`
  where they said `float64`. Over the 9,678 files of the corpus and the
  fixtures that moved two.
- **A JSON document over 4 MiB can be fitted**, and a compressed file is now
  held to `max_decompressed_bytes` on the whole-read path too.
- **A pile can keep its plans in the lock**, below: opt-in, and a lock that
  holds plans is `lock_version = 2`, which 0.3.x cannot read.

### Added

- **A JSON document that is one object is one record.** `[spec.extraction]`
  `format = "json"` gains `record = true`: the object at `pointer` (the root
  when absent) is one row, its keys in the document's own order, nested values
  as compact JSON text. An array, a scalar or a null there is refused naming
  what was found; `record` with `lines = true` is refused; it is never implied.
  A directory of such documents is a dataset like any other pile.
- **In `tdy fit`, the document is one more frame.** For a root object the
  candidates are the document as one record, then every record array in it; the
  one that alone produces the declared table is the frame, proved by
  elimination and not reviewed — so an item that carries a one-element
  `buyPrices` array is read as the item. Two that both fit are refused, naming
  `record = true` and `pointer = "…"` as the settings that choose.
- **`OPTIONS(pointer = '/a/b')` on a target column**: an RFC 6901 pointer into
  the value of the key the column binds. `tdy fit` type-checks what it points
  at and writes it as the member's `ColumnSpec.pointer`; nothing there is a
  null (a NOT NULL column refuses the member, naming the row), an object or an
  array there is a gap, and on a member not read as JSON it is refused. Must
  start with `/`, may be said once, is enforced by `tdy check` like `epoch`,
  and is part of the lock's fingerprint only when declared, so existing locks
  keep their proofs. `tdy fit` shows the binding as
  `sell<-"games"/nh/sellPrice/value`, and `--json` gives each source binding a
  `pointer`.
- **`tdy draft --records`** (and `.draft … --records` in the console) drafts
  one row per root-object JSON document even where every document is also
  read through the same array, which the plain draft keeps and now says so.
- **`tdy draft` over JSON documents** drafts each as one record: top-level
  scalars, and every scalar leaf down to four levels as a column named from
  its path (`games_nh_sellprice_value`) with `matches` and `pointer` written,
  typed over every value in the pile and counted per file — "null where
  absent" when its top-level key is in every file, so it needs no
  `if_missing` (villagerdb's 7,443 items draft and fit with no edit at all).
  A top-level array is one TEXT column of its JSON; an array further in is
  named in a note, not drafted. A pile whose documents are all read through an
  array at the same pointer keeps the draft it had, with a note naming
  `--records`.

- **`plans = 'lock'`: a pile's plans kept once, in the lock.** A target may
  declare `WITH (…, plans = 'lock')` (`'sidecars'` is the default and what tdy
  always did; anything else is refused; it is not part of `target_hash`, so
  switching voids no proof). `tdy fit` plans and proves every member exactly as
  before but writes no sidecar for a member that has none: each distinct plan
  is recorded once in the lock's `[[spec]]` table, keyed by the blake3 of its
  canonical serialisation with notes cleared, and each member names its plan
  and keeps only its own notes. A member's sidecar still wins when it exists —
  a `manual` one gives one member its own plan and is never overwritten. A
  refit re-proves each plan once, `dataset()` reads every member of a plan
  through one shared copy and refuses a plan edited in the lock, and an
  acceptance of a lock-held plan is tied to its id. On villagerdb's 7,443 item
  documents a query drops from 24 s / 1.15 GB to 5.3 s / 78 MB, a refit from
  26 s to 6 s, `.ls` from 17 s to 0.6 s, a first fit from about 100 s / 1.3 GB
  to 59 s / 407 MB, and 348 MB of sidecars become a 2.8 MB lock.
- **Each lock-held member carries `plan_check`**, a blake3 over its plan's id,
  its path, sheet, region and its file's blake3, written when the fit proves
  the plan for it. A `spec =` line pointed at another member's plan is
  refused by name ("the lock's plan … was not recorded for member a.csv — the
  lock was edited, or merged by hand; run `tdy fit T`"). A version-2 lock
  written by this branch before the binding existed has none, and every
  lock-held member of it is refused until `tdy fit` writes the lock again.
- **`tdy fit TARGET --prune-sidecars`** (and `.fit … --prune-sidecars`): on a
  `plans = 'lock'` target, moves each tool-written sidecar whose plan the fit
  proves identically into the lock and removes it once the lock is written;
  counts moved, kept (hand-written) and kept (differs). Refused on a sidecar
  target.
- **`tdy check --against`, `tdy validate`, `tdy profile`, `.accept`, `.ls` and
  the workbench read a lock-held plan**, and say it is held in the lock.
  `tdy validate --stamp` on such a member is refused: there is no sidecar.
- **Hints.** `tdy draft` writes `plans = 'lock'` (with a comment line above the
  `WITH`) for a pile of 200 files or more; `tdy fit` on a sidecar target that
  has just written 200 or more sidecars holding one plan says so once, on
  stderr.

### Changed

- **A lock that holds plans is `lock_version = 2`, which tdy 0.3.x does not
  read.** 0.3.1 fails on it before it gets to the version: `tdy query`, `tdy
  check` and even `tdy fit` print "… is not a valid lock file: TOML parse error
  at line 14, column 3 … unknown field `spec`, expected one of `lock_version`,
  `target`, …", so going back to 0.3.x means removing the lock (and the
  `plans` option, which 0.3.1 refuses first: "unknown WITH option `plans`").
  This build reads the version first and refuses an unknown one by number. A
  lock with no spec table is still version 1, byte for byte, so a target that
  does not declare `plans = 'lock'` writes and reads exactly the lock it did.
  A version-2 lock records the tdy that wrote it: `tool_version = "0.4.0"` here.
- **A refit proves conformance once per member**, not twice, and a member whose
  dry run read all of it is not read again for the magnitude check — a refit of
  the 7,443 items with sidecars is 26 s where it was 31 s.
- **`.ls` reads a directory once.** A data file with no sidecar beside it cost
  two more directory scans each.
- **A root JSON object with no array in it is read** — `tdy sniff`,
  `messy()` and `tdy draft` read it as one record (note: "this document is one
  object and is read as one record") where they declined it with "this JSON
  document contains no array of records". That includes a `.json` file holding
  one NDJSON line, which is one valid document. "No array" counts empty ones: a
  root object whose only arrays are empty (`{"status":"ok","count":0,
  "rows":[]}`) is zero records and is still declined, now naming the array and
  `record = true`; in a pile whose target binds the document's own keys it is
  read as one record, and — like any record read beside an empty array — waits
  on a person (`--accept`) before `dataset()` serves it, unless its sidecar is
  hand-written (`method = "manual"`). A root object whose every value is an object may be a map of
  records and is read below the flag line, with a note. A root object that
  holds arrays is read exactly as before, and its note now also names the
  record reading.
- **A root object with a single record array is fitted by elimination.**
  `tdy fit` used to read the one array directly; it now tries the document as
  one record beside it, so its plan carries a "frame proved by elimination"
  note, and a target the record reading also satisfies is refused as
  ambiguous rather than read through the array.
- **`tdy draft` no longer splits a JSON file at blank lines**, nor does a pile
  look for stacked tables inside one.
- **The inference prompt is `infer-v6`**: the sidecar schema it carries gained
  `record`. Sidecars record the version in their provenance.

### Fixed

- **A JSON number keeps its value, and its written digits wherever a double
  could not hold them.** tdy read JSON data
  through serde_json, which holds a number as a 64-bit integer or a double, so
  `{"id": 12345678901234567890123}` read as `1.2345678901234568e+22`, an
  integer past u64 as its nearest double, and a thirty-digit amount lost its
  tail — silently, on every JSON path (arrays, NDJSON on both executors, a
  document read as one record, a column's `pointer`, the sniffer and
  `tdy draft`). JSON data is now read by tdy's own reader, which keeps each
  number's text: a number a double held exactly reads exactly as before
  (`1e3` is still `1000.0`), one it did not reads as the file wrote it. Such
  an identifier now fits a `DECIMAL(38, 0)` or `TEXT` column, and a long
  amount lands exactly in `DECIMAL(p, s)`. A number past a double's range
  (`1E400`) is read as written into `TEXT` where the whole document used to
  be refused.
- **A float64 column of 17-digit values is now correctly rounded.** serde_json
  (as tdy builds it) read such a literal with two roundings and landed one
  unit in the last place off for about one value in ten — `0.09743057599473337`
  was served as `0.09743057599473336`. Those values now read as the nearest
  double, so a float64 column written with 17 digits can change in its last
  digit. Nothing else that a double held moves.
- **The sniffer and `tdy draft` never type float64 for a literal no double
  is**: one of more than 17 significant digits (trailing zeros not counted),
  or an integer past 2^53 that no double equals (`9007199254740993`). Such a
  column is `DECIMAL(38, s)` when every value fits and TEXT otherwise, with a
  note naming the value and what a float64 would have read; an integer past
  64 bits beside fractions is TEXT, as a column of such integers already was.
  The whole-file type check applies the same rule to every value, so one far
  past the sample widens the column too (`--quick` skips it, and says so). A
  decimal chosen from the sample takes its scale from the sample, and a later
  longer value is rounded half away from zero with its note, as for every
  sniffed decimal. Within 17 digits float64 reads the nearest double, which is
  what the type means: `0.12345678901234567` stays float64. A JSON pile whose
  `v` was an identifier past 64 bits in one document and `0.5` in another
  drafted `v DOUBLE` and served `1.2345678901234568e22`; it now drafts TEXT,
  as its CSV twin did. Nor does a draft widen such a column back to DOUBLE
  because another file in the pile holds ordinary floats: it measures every
  value and drafts `DECIMAL(38, s)` at the widest scale when all fit (no
  rounding declared), TEXT otherwise. A target that declares DOUBLE is
  unchanged.
- **A number outside a double's range is refused in a float64 column**, naming
  the row: `1E400` read as `inf` and `1e-400` as `0` — in a CSV always, and in
  JSON once the reader kept the literal. A zero written as a zero is a zero.
- **A JSON document over 4 MiB can be sniffed, fitted, previewed, drafted and
  profiled.** A capped read (the sniffer's probe, `tdy fit`'s gates and dry
  run, `preview`, `tdy profile --head`) took a 4 MiB prefix of the file, and a
  prefix of a JSON document is malformed JSON, so all of them failed with "EOF
  while parsing … column 4194304" — `tdy sniff`, `tdy draft`, `tdy fit` and a
  first `messy()` query with no sidecar included. Only a query over a sidecar
  that already existed read such a document. An array of records, or a
  document read as one record, is now parsed whole under a cap — as a workbook
  is — and the cap applies to its records. `[limits].max_file_bytes` bounds
  the read and, for a gzip, zstd, bzip2 or xz document,
  `[limits].max_decompressed_bytes` bounds its decompression; a document over
  either is refused naming that limit, in the probe as in the query. The cost
  is a whole parse where there used to be a failure: a probe of a 500 MB array
  now parses 500 MB. NDJSON keeps the 4 MiB prefix, since its records are
  lines.
- **`[limits].max_decompressed_bytes` bounds every whole read of a compressed
  file.** A whole read decompressed against `max_file_bytes` instead, so a
  query over an existing sidecar read a compressed JSON document past
  `max_decompressed_bytes`, and the refusal of one past `max_file_bytes` named
  `max_decompressed_bytes` while printing the other limit's value. Each limit
  is now checked where it means something and named with its own value.

### What a pile of one-object documents costs, and what is deferred

Measured on villagerdb's 7,443 item documents (release build): the first
`tdy fit` takes 92 s and 1.4 GB, a refit 32 s, and every query over
`dataset()` 24 s and 1.1 GB, because each member keeps its own sidecar — 47 KB
for 121 columns — and each is parsed and fingerprinted on every refit, query
and listing (`.ls` takes 17 s). 483 villager documents take 3 s to fit and
0.6 s to query. One spec shared across a pile's members is `plans = 'lock'`,
above. Still deferred, each its own slice: one row per element of an array inside a record (fan-out);
`--accept` for many members at once (it is per member); and a partial lock —
one malformed document still blocks the whole pile, by design.

## 0.3.1 — 2026-10-02

### Fixed

- **The magnitude check no longer judges a member on fewer than five values.**
  It compares each member's median absolute value per numeric column with the
  pile's, and a one-row file's "median" is that row, so a pile of small files
  was flagged on ordinary variation: 5,000 one-row CSVs (`id;name;price`, random
  prices) fitted, yet 476 of them waited on a person and `dataset()` refused the
  pile. A member now has a typical value for a column only with at least five
  non-null values in it (within the bounded head the check already reads); below
  that it is neither flagged for the column nor counted toward the pile's median
  or the three members the check needs. The threshold (10×), the reason's
  wording and its place in the lock are unchanged. The same 5,000-file pile now
  fits with no review and `dataset()` serves all 5,000 rows. A lock written by
  0.3.0 for such a pile keeps its recorded review reasons, and `dataset()` keeps
  refusing it, until the next `tdy fit TARGET`: the reasons are stored in the
  lock and recomputed only by a fit, which rebuilds every member's entry. Run
  `tdy fit TARGET` once after upgrading; no sidecar changes, and a member that
  is still judged and still out of scale is asked about again.

## 0.3.0 — 2026-10-02

*0.2.1 was never published; its entries, below, ship with 0.3.0.*

The pile release. 0.2.0 made a single file read correctly; this one is about
the dataset a pile of them becomes. A member of a dataset may now be one sheet
of a workbook or one of several tables stacked in a file; compressed exports are
read rather than refused; the spec language gains the shape operators the
operator catalogue (`docs/design/2026-09-05-munging-taxonomy.md`) found missing;
readings no value in a file can establish — a rounding, an epoch unit, the
century of a two-digit year — are declared in the target rather than guessed;
and `tdy profile` shows what a column holds. Two more checks ask a person
before a pile joins: a member in a different unit from its siblings, and a
reading the target did not declare.

**Upgrading changes what some piles do, deliberately**, and the next section
lists every such change. As with 0.2.0, a fresh sidecar is not invalidated by
the upgrade: its file's blake3 still matches, so a `<file>.tdy.toml` written by
0.2.0 keeps being used — and then re-proved, against the target and by a dry
run, on every `tdy fit` and every `dataset()` query, which is where most of the
changes below take effect. A 0.2.0 lock keeps its proofs too, when its target
declares none of the new options (*Locks*, below).

### Changed — what you will notice upgrading from 0.2.0

- **Rounding onto a declared scale is refused unless the target says so.** In
  a pile, a value with more fractional digits than its `DECIMAL` column's scale
  is a gap naming the value, unless the target column declares
  `OPTIONS(round = 'half_away')` (the one mode, part of `target_hash`). The
  executor enforces it too, not only the planner: a fitted sidecar carries
  `parse.round = "error"` unless the column declared rounding, so whole-file
  verification refuses a late value the probe never saw, naming its row. A
  sidecar with `round` unset — every sidecar 0.2.0 wrote, and every sniffed one
  — still rounds half away from zero, and its note says so; `messy()` is
  unaffected.
- **An epoch reading in a pile member waits on a person unless the target
  declares the unit.** Any `epoch = …` in a member's sidecar, or a format
  reading `%s` (which is epoch seconds), is now a review reason — "`datum`
  reads integers as time (epoch = …), which no value in the file states" —
  dropped only when the target column declares that very unit with
  `OPTIONS(epoch = '<unit>')`. A declared unit is enforced, not advised: a
  member column read with another unit or none is refused, naming both. A
  hand-written epoch sidecar that joined a pile silently under 0.2.0 asks for
  one `--accept` (or the declaration); `messy()` queries are unaffected, since
  review is a pile concept.
- **A `%y` date column in a pile waits on a person, naming the century window
  in force** — declared with `year_pivot`, or chrono's default (00–69 → 20xx,
  70–99 → 19xx). A target column declaring exactly that window with
  `OPTIONS(year_pivot = 'N')` authorises it with a note and no review.
- **Body transforms see rows after the ragged policy on both executors.** This
  reaches only the materialising executor — which runs a delimited spec the
  streaming one cannot take, or any spec under `TDY_NO_STREAM=1` — and only a
  headerless delimited file with a whole-row `drop_rows_matching` or
  `remove_empty`. The streaming executor always applied `ragged` as it read and
  is unchanged; a spec that promotes a header was already rectangularised
  before its body transforms. In that one case the materialising executor
  tested a row before the policy had judged it. Now, under `ragged = "error"`,
  a file whose too-wide row such a `drop_rows_matching` removed is refused, as
  the streaming executor already refused it; under `truncate_extra` the two
  transforms test the truncated row, so the row count can change to what the
  streaming executor already returned. The sniffer chooses `pad_nulls`, so a
  sniffed spec is unaffected.
- **A sheet's blank body rows are no longer all-NULL records.** They inflated
  `count(*)` on any sheet with spacer rows. They are dropped past the last
  framing transform, so a hand-written `skip_rows` still counts the rows it
  was written against, and `fill_down` leaves a blank row blank rather than
  filling it into a record.
- **Members are named relative to the target**, however the glob or
  `--accept` spells them. An absolute glob used to put absolute paths in the
  lock, which `--accept` could then name by neither spelling. A lock written
  that way drifts once: `dataset()` refuses it, naming each member as not in
  the lock, and the next `tdy fit` re-plans the members under their relative
  names and asks for their acceptances again.
- **`transpose` and the plain types refuse stray keys.** serde accepts and
  drops any key beside the tag of a unit variant, so `op = "transpose"` beside
  `rows = 5`, or `type = "utf8"` beside a `format`, loaded silently. Both are
  now refused, naming the field. The JSON Schema is unchanged.
- **`PROMPT_VERSION` is `infer-v5`** (0.2.0 recorded `infer-v3`): the JSON
  Schema stated in the prompt carries the spec additions below, the last two
  bumps for `remove_empty` and `year_pivot`, then `excel_days`. It is recorded
  in an inferred sidecar's provenance and compared with nothing.
- **A workbook with several fitting sheets, or a file with several stacked
  tables, becomes several members in a pile.** 0.2.0 refused the first as an
  ambiguous frame. Each sheet member is fitted on its own and joins without
  review; each table split out of a stacked file waits on `--accept` (see
  *Added — piles*). A single file given to `tdy fit TARGET FILE` still refuses
  several fitting sheets, and names a stacked split it did not make.
- **A member 10× above or below its siblings waits on a person.** With three
  members or more, each member's median absolute value per numeric column is
  compared with the median of those medians; the reason names the column, both
  medians and the factor. It lives in the lock, not the sidecar — it is a fact
  about the pile.
- **Compressed files are read, not refused.** 0.2.0 read a gzip file as text
  and returned one confident column of mojibake. gzip, zstd, bzip2 and xz are
  now decompressed (see *Added*); lz4 and zip are refused by name. A sidecar
  0.2.0 wrote for a compressed file still matches its fingerprint — that is
  over the compressed bytes, then and now — so its old frame keeps being used,
  now over the decompressed text (on a gzip CSV: one text column holding each
  whole line, at the old low confidence), until the sidecar is deleted or the
  file re-sniffed with `tdy sniff FILE --force`.
- **Locks.** A lock written by the published 0.2.0 stays valid when its target
  declares none of the options added since (`round`, `epoch`, `year_pivot`,
  `provenance`), and its sidecars are reused as they are. A lock written by an
  unreleased build between 0.2.0 and 0.3.0 (0.2.1 was never published) is out
  of date once: `dataset()` refuses it until `tdy fit TARGET`, which reuses the
  sidecars.

### Fixed — both found by the Pollock benchmark

Running `scripts/run_pollock.py` over 2,290 files with one isolated deviation
from RFC 4180 each turned up two things nothing in the tree had:

- **A width mismatch on a nameless table now explains itself.** Two files
  failed with `resolving output column col_13: no column named col_13;
  available columns: [col_1, …, col_12]` — true, and useless to the person
  reading it. The spec's columns come from a 16 KB head+tail sample while the
  table comes from the file, and when parse state crosses the boundary between
  them (an unbalanced quote is the usual way) the two split rows differently
  and disagree about the width. When both the wanted name and every name the
  table has are the generated `col_N`, the error now gives the file's real
  width and names the likely cause — verified: re-reading that file with
  `quote = "'"` takes 61 of its 84 rows to a uniform 9 fields.

  The *outcome* was already safe — a loud error, no sidecar written — and
  stays so. What changed is that the message is about the file.

- **Discarding the top of a file and finding no header is no longer a
  confident read.** 32 files reached confidence 0.80 — exactly the escalation
  threshold — in a state where tdy had thrown a leading row away *and* could
  not name a single column. Skipping the top of a file is a guess that a
  header below it corroborates; with no header found anywhere, nothing
  corroborates it, and the row discarded may have *been* the header, malformed.
  The two doubts now compound (0.80 → 0.65), which puts such a file in the band
  where a human looks and a backend escalates.

  Discarding the row is unchanged and deliberate: a three-field row is not a
  header for nine columns, and inventing names from a mis-parsed row is exactly
  the mis-mapping the design refuses.

### Fixed — found since

- **A lock written by 0.2.0 is no longer refused as out of date.** The one
  code change made while preparing this release. `target_hash` hashed `round`
  and `provenance` for every target, though its own comment said an absent
  option hashes nothing, so every 0.2.0 lock failed with "the target
  declaration changed, so every member must be re-fitted". Every option added
  since 0.2.0 now contributes to the hash only when declared, inside its own
  column's segment, and the hash 0.2.0 wrote for
  `testdata/drifting_exports/sales_ok.tdy.sql` is pinned as a test. A lock
  written by the 0.2.0 binary over that pile queries unchanged: 36 rows,
  57,340.00.
- **Padded title lines in a CSV are skipped as titles.** A leading run of lines
  whose only filled cell is the first (`Table 1. …;;`, a title padded to the
  table's width as Excel writes CSV) is skipped as one-field title lines are —
  only when the row after it is then promoted as the header with two or more
  filled fields, so a single-column file with a trailing `;`, or a first record
  with empty fields, reads exactly as before.
- **The streaming executor measured a table's width over rows `skip_rows`
  drops**, so a title line wider than the table added phantom columns the
  materialising executor never had.
- **A `truncate_extra` refusal names the right cure.** A spec naming a
  generated `col_N` beyond the modal width is told the policy truncated wider
  rows and that `pad_nulls` keeps them, on both executors, instead of being
  pointed at `quote`.
- **A long-form member is told it is long-form.** A file whose values in one
  column are the target's declared names is diagnosed as such (`kind =
  "long_form"`), rather than sent after a `matches` spelling that does not
  exist — and, being a settled answer, it is no longer sent to the model for
  another frame.
- **`tdy draft` declares what its own draft needs.** A `DECIMAL` drafted from a
  currency-formatted cell holding float noise carries `round = 'half_away'`, so
  the unedited draft fits the file it came from; a draft written to a target in
  another directory names its files (a glob relative to the current directory
  only when they are at or below it, absolute otherwise), for `tdy draft` and
  the console's `.draft --to` alike.
- **A sidecar the loader refuses is not discarded in silence.** It is still
  re-planned, and the member now carries a note saying so.

### Added — reading

- **A per-column JSON `pointer`.** `Extraction::Json` gives the union of every
  record's keys and serialises a nested value back to a JSON string — honest,
  since nothing is lost, and unreachable, since DataFusion has no JSON
  functions to open it downstream. A column may now declare an RFC 6901
  pointer into its source value:

  ```toml
  [[spec.columns]]
  name = "city"
  source = "addr"
  pointer = "/city"
  ```

  Arbitrary depth works (`/a/b/c`), and the same source column can be opened
  more than once at different paths. A pointer that does not resolve is a
  **null** — a key some records lack is the ordinary shape of a JSON export,
  and the union-of-keys rule already says so. One that lands on an object or
  an array is an **error**, because the column would quietly go back to
  holding JSON text, which is the state a pointer is declared to get out of.
  `validate` refuses a pointer on a non-JSON extraction.

- **`epoch` reads integer timestamps in milliseconds and microseconds.**
  Seconds already worked and nobody had noticed: `format = "%s"` is chrono's
  own epoch specifier and tdy passes the format straight through. What was
  missing is the two scales chrono has no spelling for — the milliseconds
  JavaScript and Java hand out, and the microseconds some databases do.

  ```toml
  parse = { epoch = "milliseconds" }
  dtype = { type = "timestamp", format = "%s" }
  ```

  `validate` requires `format = "%s"` beside it: the format and the option are
  two statements about how to read the same value, and a sidecar where they
  disagree (`%Y-%m-%d` beside `epoch = "milliseconds"`) says nothing true. On
  a `date` column the instant truncates toward the epoch, so 23:59 still
  belongs to the day it falls in. A fractional value is an error rather than a
  rounding — an epoch is a count, and `1748736000.5` in a timestamp column is
  something to look at.

  Since then: `epoch = "excel_days"` reads a spreadsheet serial (below), a
  target can declare the unit, and in a pile an undeclared epoch waits on a
  person (*Changed*, above).

- **`source_name`: where a file *is* becomes a column.** The period a monthly
  export covers is very often only in its filename, and forty CSVs whose
  canton appears nowhere but their path are an ordinary pile.

  ```toml
  [[spec.transforms]]
  op = "source_name"
  name = "jahr"
  from = "file_stem"      # file_stem | file_name | sheet | path | region
  pattern = "(\\d{4})"     # optional: the capture becomes the value
  ```

  `constant` could hand-write this per file, at the cost of the review gate
  firing on every member — the right gate for an arbitrary constant and the
  wrong one for a fact tdy can read off the path. This is derived, not
  invented, so it carries no review. It may only add, never shadow, and a
  pattern that does not match is an **error**: a silently empty `jahr` on one
  member of twelve is invisible in any single file and is exactly what this
  prevents. `from = "sheet"` reads the sheet of a sheet member and
  `from = "region"` the ordinal of a stacked table (see *Added — piles*).

  Internally, `RawTable` now carries where it was read from, set by `extract`
  — the only place that knows — rather than a path being threaded through
  nine `apply_transforms` call sites. Same reasoning as `col_offset`: it is a
  property of the extraction, and passing it separately would be a second
  thing that could disagree with the rows.

- **`WITH (provenance = 'true')`: a row can say where it came from.** Adds
  `_member` (the member's name as the lock records it, relative to the
  target — `book.xlsx#Q1` for a sheet member) and `_row` (1-based **within
  that member**) to what `dataset()` returns.

  tdy proved which files a dataset contains, what shape they land on and what
  a human accepted — and then a row in the result carried no trace of which
  member and which line produced it. An error message could always name a row;
  a query never could.

  Opt-in, because a dataset's schema is what the declaration says it is and no
  column may appear that the declaration did not ask for. Part of
  `target_hash` for the same reason `if_missing_null` is: turning it on
  changes the shape, so it voids the proofs that were about the old one.
  Conformance still compares a member's spec against the *declared* columns —
  `_member` and `_row` are `dataset()`'s to fill, since only it knows which
  member a row came from.

- **`transpose`: rows become columns.** The cure for a file laid out for
  reading rather than analysis — variables down the left, observations across
  the top, which is what every print-friendly export and hand-built management
  sheet produces. Nothing in the spec language could reach such a file before:
  `unpivot` turns wide into long but cannot make the first *column* into the
  header.

  ```toml
  [[spec.transforms]]
  op = "transpose"

  [[spec.transforms]]
  op = "promote_header"
  rows = 1
  ```

  No options, deliberately. After the flip the values that were the first
  column are the first row, so `promote_header` does what it always does and
  the header a `matches` clause addresses is the file's own spelling of those
  labels. It must come before `promote_header` — the two disagree about which
  direction the names run — and `validate` refuses the other order, and a
  second transpose, before anything is read.

  A truncated table is refused rather than flipped: every row a partial read
  never saw would have been a *column*, so the result would be the wrong shape
  rather than merely short. It runs on the materialising executor, since the
  first output row cannot be emitted until the last input row is read.

  **Never inferred.** The sniffer notes the shape — "the header is 3 period
  labels and the first column holds names" — and names *both* cures, because a
  transposed report and an ordinary wide report have the same signature and
  what separates them is what the rows mean. Measured on 400 real corpus files:
  the note fires once, on a file that genuinely wants `unpivot`.

  Closes the largest gap the operator catalogue found (C8).

- **`split_column`: one column becomes several.** By a literal delimiter, by
  character positions, or by a regex's capture groups; the source column is
  replaced in place, so the header keeps its shape and `columns` addresses the
  parts by name.

  ```toml
  [[spec.transforms]]
  op = "split_column"
  source = "name"
  into = ["last", "first"]
  by = { kind = "delimiter", value = ", " }
  ```

  It is **total by construction**: a delimiter split stops after `into.len()`
  parts and keeps the remainder in the last one, so a value can never yield
  more parts than there are names for it. It can yield fewer, and that is an
  error naming the row and the value — padding a short row silently is how a
  split loses the second half of every value that happened to contain no
  separator. `on_short = "null"` declares the tail optional (`"Zürich"` beside
  `"Zürich, ZH"`), fills the missing parts with nulls and keeps the head.

  Never inferred: choosing where to cut a value is a judgement, and the file
  does not contain it. Runs on the materialising executor for now — it rewrites
  the header's width as well as each row's, which the streaming planner
  establishes once up front.

  This closes the one gap the operator catalogue found in every survey it ran:
  Potter's Wheel's `Split`, tidyr's `separate`, Power Query's "Split Column by
  Delimiter" — the most common munging operation, and the only one of the three
  most common with no declarative form in tdy.

- **`fill_down` takes a `direction`.** `down` (the default, and what it always
  did) carries the last non-empty value forward — the merged-cell and
  written-once-at-the-top layout. `up` carries it backward, which is the same
  layout with the label written at the *bottom* of its group, as
  French-language and some accounting exports write it. The two are different
  readings of the same file, so it is declared rather than guessed.

  A spec with `direction = "up"` runs on the materialising executor:
  `stream::can_stream` refuses the shape, because carrying a value from a row
  the reader has not reached yet is the one thing a forward-only pass cannot
  do. No spec is refused for it — only executed the older way.

  *Library note:* `Transform::FillDown` gained a field, so code constructing
  the variant directly needs `direction: Default::default()`. Sidecars are
  unaffected; the field defaults and is omitted when it is `down`.

- **Compressed inputs.** gzip, zstd, bzip2 and xz — recognised by their bytes,
  so a `.csv` that is really gzip counts — are decompressed once per run into a
  process-lifetime cache that every reader, both executors and drift then use,
  bounded by a new `[limits].max_decompressed_bytes` *before* the copy exists.
  The sidecar fingerprints the compressed bytes and records
  `compressed = "gzip"`. The four decoders were already in the tree through
  `zip`, so the new direct dependencies (`flate2`, `bzip2`, `xz2`, `zstd`) cost
  no compilation.
- **`remove_empty` drops all-empty rows** — a delimited row carrying only its
  delimiters (`;;;`). Rows only: the `columns` list stays the only projection,
  and an all-empty column gets a sniffer note saying to omit it. Never inferred.
- **`epoch = "excel_days"` reads a spreadsheet serial** — whole days since
  1899-12-30 on a `date`, the fraction as the time of day on a `timestamp`,
  from the digit string by integer arithmetic and rounded to the millisecond (a
  spreadsheet writes ~15 significant digits). A serial below 61 or past
  9999-12-31 is refused naming its row, and so is a time of day on a `date`.
  The sniffer notes an integer column whose name and values read like serial
  dates, and names the declaration; nothing is converted unasked.
- **`year_pivot` declares the century of a two-digit year** (0..=100): below
  the pivot is 20xx, at or above it 19xx. Only on a `date` or `timestamp` whose
  format reads `%y`.
- **Two more sniffer notes, nothing converted:** a column of percentages
  (`45%` — 45 or 0.45 is the author's to say), and the serial-date note above.
- **A header run is adopted, not only a header row.** Official statistics put
  title lines and the header in one run, blank rows, then the data; a run
  directly above a block whose last row has the block's width is that block's
  header run. Over a promoted header that reads like data it is adopted only as
  a review reason naming the row read as data.

### Added — piles

- **Workbook members.** A member is a path and an optional sheet: a workbook
  several of whose sheets produce the declared table becomes one member per
  sheet (`book.xlsx#Q1`), each fully fitted, with its own sidecar
  (`book.xlsx#Q1.tdy.toml`) and its own acceptance. Drift stays per file — the
  file's hash covers every sheet — and a file listed both whole and by sheet is
  drift. A typed reference is resolved against the members that exist, never
  split by rule, and one that could mean two members is refused naming both.
- **Regions: several tables stacked in one file or sheet.** A file or sheet is
  split at runs of blank lines or rows; each block that passes the gates
  becomes its own member (`report.csv#2`, `book.xlsx#Q1#2`), and each waits on
  `--accept`, because a blank row proves a boundary exists, not that the blocks
  are the same kind of table. Exactly one proper block is a plain member with a
  note and no review — unless something table-shaped was discarded around it,
  which is asked about. Runs too small to be tables are named in a note.
  `tdy draft` splits blocks the same way and drafts each block's columns.
  Side-by-side tables in one sheet are out of scope.
- **Declared readings.** A target column can say what no value in the file
  can: `OPTIONS(round = 'half_away')` on a `DECIMAL`, and
  `OPTIONS(epoch = '<unit>')` or `OPTIONS(year_pivot = 'N')` on a `DATE` or
  `TIMESTAMP`. All three are part of `target_hash`. A declaration authorises the reading — `fit` binds through it
  with a note and no review — and undeclared, `fit` never tries a `%y` format
  or an epoch: a column only those read is a gap naming the option.
- **The magnitude check** (*Changed*, above), and two refusals that keep
  member names unambiguous: a pile in which two members would share one name
  (a file literally called `report.csv#2` beside a split `report.csv`) is
  refused whole, and an `exclude` entry matching both a file and a member is
  refused as ambiguous.

### Added — profiling

- **`tdy profile` says what each column holds**: non-empty and empty counts,
  distinct values, min and max, the top five, and the *shapes* values take
  ("94% look like `9999-99-99`, 6% like `99.99.9999`"), over the framed raw
  table and the whole file. One library function behind four doors:
  `tdy profile`, the console's `.profile`, `p` in the workbench, and a
  read-only MCP tool. It streams — about 12 MB peak on a 50 MB CSV — and every
  bound it hits is stated in the output. A profile is evidence for a person;
  nothing reads one to change a spec.

### Added — the workbench and the console

- **The workbench draws real widgets from a palette by meaning**: the pile as
  a table with one column per declared column, green for fits, red for gaps,
  yellow for review, no lock and dry run; floating help and confirm popups;
  a header naming the root, the target and its lock state, the backend and a
  DRY RUN badge; a console that wraps.
- **Getting around a pile**: `g`/`G` jump between members that need
  attention, `/` filters the pile to them, a multi-sheet workbook's title names
  the sheet on show, a region member's names its rows, and a column decision
  shows the column's first raw values beneath it.
- **The edit loop closes**: a successful `$EDITOR` round-trip on the target or
  a member's sidecar re-fits (dry run); a change made elsewhere is named in the
  status line and never refits on its own.
- **The console's Up recalls history by what you have typed**, as fish does.

### Library notes

- `Transform` gained `SourceName`, `Transpose {}`, `SplitColumn` and
  `RemoveEmpty {}`; `FillDown` gained `direction`; `ColumnSpec` gained
  `pointer`; `ValueParsing` gained `epoch`, `round` and `year_pivot`;
  `Extraction::Delimited` gained `region` and `Extraction::Excel`
  `region_ordinal`. Code constructing these directly needs the new fields;
  sidecars are unaffected, since every new field defaults and is omitted when
  unset.
- `rustls` 0.23.45 in the lockfile, for RUSTSEC-2026-0285.

## 0.2.1 — 2026-09-06

One correctness fix, in the same class as 0.2.0's: a spec that passed every
gate and produced a number wrong in its **sign**.

### Fixed

- **Accounting negatives no longer read as positive.** `(1,234.50)` is minus
  1234.50 in every ledger ever printed, and `1234.50-` is the same claim in
  mainframe dialect. Neither parses as a number, so the only repair the spec
  language offered was `strip` — which deletes the marker and yields
  **+1234.50**, through `validate`, through the dry run, into a fingerprinted
  sidecar, invisible in any single row and wrong by twice itself.

  Three changes close it:

  - **`parse.negative = "parentheses" | "trailing_minus"`** says what the
    marker *means*, so the value can be read correctly. It applies after
    `strip` and before the separators, so `(CHF 1'234.50)` works: strip takes
    the symbol, `negative` takes the bracket. Only valid on a numeric column.
  - **A `strip` that would eat a sign marker is now refused at execution**,
    naming the row, the value and the remedy. It is checked against the data
    rather than refused in `validate`, because a `strip` that never meets a
    bracket is perfectly fine and only the file knows which it is.
  - **The sniffer reports the shape instead of guessing at it.** A column
    written that way stays text, gains a note saying which declaration would
    type it, and loses confidence. It is never inferred: `(5)` is a footnote
    marker at least as often as it is minus five, and that is a judgement
    about what the file's author meant.

  `(-5)` — a sign *and* a marker — is an error rather than a guess, since it
  reads as minus five to one author and plus five to another.

**No existing results change**, unless a hand-written sidecar was stripping
sign markers: such a spec now fails loudly where it used to return positive
numbers. That is the fix. Sniffed sidecars are unaffected — the sniffer never
typed these columns in the first place.

## 0.2.0 — 2026-09-05

A correctness release. Two systematic audits of a 9,881-file corpus of real
public data found nine defects in 0.1.0 where tdy returned a plausible wrong
answer instead of a right one or a loud error — the single thing this tool
promises not to do. All nine are fixed, each with a regression test written
against the correct behaviour and a committed fixture reproducing the shape.

**Upgrading changes results on affected files, deliberately.** Row counts go
up where rows were being dropped; a spreadsheet money column that came back
`float64` now comes back `decimal`, which changes the Arrow schema downstream
code sees; and confidences and `notes` move. That is why this is 0.2.0 and
not 0.1.1.

**Existing sidecars are NOT invalidated by upgrading, and this matters here.**
A sidecar is fresh when the file's blake3 still matches; the tool version
that wrote it is recorded but never compared. So a `<file>.tdy.toml` written
by 0.1.0 keeps being used verbatim — including a spec carrying one of the
defects below, such as a `skip_rows` that eats real rows or a money column
typed `float64`. **To get these fixes on files you have already sniffed, you
must re-sniff them**: delete the sidecar and run `tdy sniff` again, or
`tdy fit` the target again for a planned pile. Sidecars marked
`method = "manual"` are yours and are left alone either way.

### Fixed — silent data loss

- **Rows dropped while hunting for a header.** The Excel sniffer chose the
  header as "the first row with ≥60% of the grid width populated, followed by
  a row with ≥50%", then skipped everything above it. Both bars are fractions
  of the *grid* width and the second is asked of the row *after* the
  candidate, so on a wide ragged sheet a header filling every column is
  rejected because the first data row under it is sparse — and the scan walks
  into the data until two consecutive rows happen to be dense enough, keeping
  the skip even after deciding the row it found was not a header. One audited
  workbook returned 61,952 of 62,168 rows, discarding seven universities,
  while reporting only "skipped 217 leading row(s) before the header". tdy now
  never skips past a row that is itself a header.
- **An ordinary last row deleted as a "total".** The footer check dropped a
  file's last row whenever any field matched a total-like label, with no
  corroboration. Where `subsector = "total"` is a routine category (2,288
  occurrences in one audited file), the last row — an ordinary record — was
  silently deleted. A trailing row is now treated as a summary row only when
  its label occurs at most once elsewhere in that column, corroborated against
  the sample's tail rather than a head-only probe.
- **A data record absorbed into a column name.** Header promotion fired
  whenever row 1 looked like a row of distinct labels, even when every row in
  the file has that shape — a path list, a `requirements.txt`, a single-line
  version file — deleting a record. Promotion is refused for a one-row table,
  and for a single-column table whose rows all share the first row's shape,
  with a doubt naming the ambiguity.

### Fixed — silent wrong values

- **Accented text returned as mojibake.** A file that is valid UTF-8 as a
  whole, but whose 4 KB tail sample begins mid multi-byte sequence, failed the
  "valid UTF-8 is UTF-8" check once head and tail were fused into one buffer,
  and fell through to charset detection, which settled on windows-1252 at
  confidence 0.80 with no warning. Head and tail are now checked
  independently.
- **Money read through binary floating point.** A spreadsheet column whose
  cells carry a *currency* number format is now typed `decimal`, not
  `float64`, so sibling money columns cannot disagree and results do not carry
  IEEE noise where the sheet shows cents. calamine does not expose the cell
  format, so `tdy` reads `xl/styles.xml` and the sheet XML from the workbook
  zip directly. The scale is the widest fractional part any sampled value
  actually has, so parsing at it never rounds a digit away; a currency column
  whose separator is ambiguous, or whose noise would need an implausible
  scale, is left as `float64` and says why rather than round a real value.
- **Interior aggregate rows counted as data.** The summary-row check only ever
  saw the file's *last* row, so anything below a `Total` — a blank line, a
  disclaimer, a legend block — hid it completely and it was read as an
  ordinary record, doubling every `sum()` over that column. Across 320 corpus
  files this now identifies 11 such rows, all genuine, none spurious. The row
  is reported rather than removed: which rows are safe to drop is a decision
  for a human with `drop_rows_matching`.
- **A late-starting column stayed text forever.** Whole-file type verification
  only widened a guess that had failed, and a text guess never fails, so a
  column whose first 500 rows are all null stayed text even when the rest of
  the file was clean numbers. Such a column is now typed from the whole file —
  and never narrowed to `float64`, which would have reintroduced float money.

### Added — warnings where tdy cannot be sure

- A legend or footnote block below the table, and a header repeated mid-file
  between concatenated sections, are both now reported. Neither is removed.
- A single-column all-text file gets a doubt naming *why* header and record
  are indistinguishable there, instead of the generic "no header row
  detected".

### Changed — warnings that were firing on correct output

- "Nearly every column typed as text; the layout may be misread" no longer
  fires when the file supplied its own column names. It was unearned on data
  that is simply textual — recipes, categories, episode notes, names — where
  it was the only thing pushing an otherwise correct parse below the
  escalation threshold, which is how people learn to ignore warnings.
- The trailing legend/footnote detector no longer claims a whole table. Its
  backward walk stops only at a full-width row, so on a sheet of uniformly
  sparse rows it ran to the top and advised deleting every row of data. A
  block must now have data above it and be mostly prose.

## 0.1.0 — 2026-09-03

First release.
