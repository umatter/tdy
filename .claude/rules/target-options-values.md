---
paths:
  - "src/{target,conform,fit}.rs"
  - "tests/{encoding,format,source_column,list_options,na_values,whitespace}.rs"
---

# Target options that say how values and files are read

**Declared readings are in (2026-10-02).** Two column options name a reading no value can
establish: `year_pivot = 'N'` (the century of a two-digit year) and `epoch = '<unit>'` (a
count: `seconds`/`milliseconds`/`microseconds` since 1970, or `excel_days`, a spreadsheet
serial — `EpochUnit::ExcelDays`, parsed from the digit string by `engine::excel_serial_micros`,
the fraction rounded to the millisecond since a spreadsheet writes ~15 significant digits,
serials below 61 or past 2958465 refused naming the row before any arithmetic, a time of day
on a DATE refused rather than dropped).
Both are DATE/TIMESTAMP only, refused when set twice, refused together, and part of
`target_hash`. **A declaration authorises a reading**: undeclared, `fit` never tries a `%y`
format or an epoch (a column only `%y` reads is a gap naming the option); declared,
`fit::dated` adds the two-digit formats — every day/month/year order per separator, or a
short list silently chooses the order — with that pivot (`date_order` settles a conflict as
for `%Y`), or binds through the epoch unit as the *only* reading, and the binding carries a
note and **no review** — the reviewed `.tdy.sql` is the authorisation, as for `round`. That
exemption is `fit::review_reasons_for(spec, target)`, used wherever a target is in hand
(`fit`, `fit_pile`'s sidecar reuse, the console's `.accept`): it drops a `%y` reason only when
the target column declares exactly the pivot the spec reads, so a hand-written `%y` under no
or another declared window still waits on a person. Likewise **any `epoch` in a spec is a
review reason** — `format = "%s"` alone included, which is epoch seconds
(`spec::effective_epoch`, the one answer review and conformance both use) ("`datum` reads integers as time (epoch = excel_days), which no value in the
file states"), dropped only when the target column declares that very unit — so a
hand-written epoch sidecar that joined a pile silently before 2026-10-02 now waits for one
`--accept` (or the declaration); a `messy()` query is unaffected, review being a pile
concept. And a declared `epoch` is **enforced**, not advised: `conform::conforms` reports a
`Mismatch::Reading` for a member column read with another unit or none, so a hand-written
sidecar CONTRADICTS and an edited one is refused by every `dataset()` query, naming both
units. `draft` declares neither. The sniffer's
serial-date note now names the declaration instead of SQL.

**Rows read that look like notes, and a declared missing-value token (2026-12-07).** Two
follow-ups to the cut of notes under a table (`target-options-shape.md`). A plan that *passes* and reads a trailing run of one-cell rows as records
now says so: `fit::note_rows_read_as_data` (called by `fit_with_frame` at `Rigour::Full`, one
more read of the framed table) adds a shown note (`fit::ONE_CELL_ROWS_READ`) quoting the first
row and the `skip_rows` tail that would cut the run — a note only, never a cut or a review,
since the rows read and nothing proves they are not data. It is held to a legend's shape: every
cell of the run under a column the plan reads as text or does not read (a cell that reads as a
date or number is a key with its values missing), no one-cell row further up the table
(`TrailingRun.interior`), and no `unpivot` in the plan. Its wording must not contain "notes
under the table", which tests use to mean the cut. And `OPTIONS(na_values = '....., x')` on a
target column (`TargetColumn::na_values`) declares what the source writes for "no value":
`type_for` adds the tokens to the column's `ValueParsing.na_values` (the only ones a TEXT column
gets), on the value column of a wide reading too. Never inferred; refused on NOT NULL and on the
`from = 'header'` column; hashed into `target_hash` only when set; enforced by `conform`
(`Mismatch::NaValues`: a spec column lacking a declared token), which is what re-plans tdy's own
sidecars when a token is added. Retraction is the other direction and conformance cannot see it
(a spec may null more than the target lists, as a person's sidecar does): `fit_pile` re-plans a
tool-written plan that nulls a token neither `sniff::NA_TOKENS` nor the column's declaration
names (`report::undeclared_na`, cached per lock-held plan id) — found when the README example,
with the option removed, still said "fits (existing spec)". `type_for` is now a wrapper over `type_one` that, for a nullable
column that fails, appends a hint naming the option when the column holds cells with no digit
and no letter (at most four distinct, none with a comma) and reading exactly those as NULL makes
it type. `tests/na_values.rs`. Corpus: the infrastructure workbook's `Avg age priv FA` fits
under `sheet`, the wide pair and `na_values = '.....'` — 9,682 rows, 9,588 non-null, sum equal
to a Python pass — so all eight wide workbooks of §9.1 of `docs/design/2026-12-05-shape-in-the-planner.md` are read.

The paired-files study (`evaluation.md`) found one silent wrong value and the fixes below. A
wrong guess of a text encoding: `sniff::settle_encoding` (called by `sniff_opts` before
`verify_types`) decides a text extraction's encoding from the whole file when verification is on
— valid UTF-8 leaves it as it was, anything else is `sample::detect_encoding` over the bytes an
execution would judge, written into the spec with a note (`sniff::ENCODING_GUESSED`, carried by
`fit` and shown in the pile report); `sniff::is_multibyte_guess` names the encodings under which
an ASCII byte can be a trail byte, and such an encoding in a spec is a review reason
(`fit::review_reasons`) and caps the sniffer's confidence at 0.5. `fit_pile` re-plans a
tool-written plan with `encoding` unset whose member is not valid UTF-8 (one
`stream::valid_utf8` pass). A hand-written sidecar with `encoding` unset is still guessed per
query — refusing it would break existing sidecars. And `engine::regions_of_lines` keeps quote
state (`quote_open_after`, under the candidate delimiter most frequent in the reader's first
buffer), so a blank physical line inside a quoted cell is not a boundary.
`sniff::SUMMARY_ROW_DROPPED` is now a shown note. `ValueParsing::keep_whitespace` (utf8 only,
not beside `strip`; `build_column_at` skips its trim, so a whitespace-only cell is a value and
an empty one still NULL) is declared by `OPTIONS(whitespace = 'keep')` on a TEXT column
(`TargetColumn::keep_whitespace`): never inferred, hashed only when set, and enforced by
`conform` in **both** directions (`Mismatch::Whitespace`) — unlike `na_values`, the two readings
give different values either way, and the equality is also what re-plans tdy's own sidecars when
the declaration changes. It is a schema change, so `PROMPT_VERSION` became `infer-v7`. The pile
report also shows the frame's leading-skip note (`sniff::is_skipped_leading_note`).
`Regions::header_run` adopts a run whose last row is as wide as the window's first row **or its
widest** (`window_widest`): the study's `PCA_Report_FY18Q1.xls` was refused headerless because
its first record lacks one value (`regions_header_short_first_row.xlsx`; a text file of that
layout is refused before and after, for its band row). The second wave (six cases outside
tidytuesday, on the build with these fixes) found two more: `report::undeclared_na` counted
`sniff::NA_TOKENS` as built-in for a TEXT column, which reads none of them, so a retracted
`na_values = 'NA'` kept nulling under "fits (existing spec)" (`tests/na_values.rs`); and
`Target::timezone` is now stored canonically (`engine::canonical_offset`), since 'UTC' as
written conformed to no spec (`tests/conform.rs`). What else cost a sidecar or structural SQL in
the study is declarable since, here or in `target-options-shape.md`: a column from the file
name, a comma in a list item, section labels, a multi-row header and cell ranges
(`tests/encoding.rs`, `tests/regions.rs`, `tests/whitespace.rs`).

**A target can declare the text encoding (2026-12-10).** `WITH (encoding = 'windows-1252')` —
`Target::encoding`, stored as encoding_rs's name lowercased (`'latin1'` is `windows-1252`),
UTF-16 and unknown labels refused, hashed into `target_hash` only when set. The stance, chosen
over "every text member is read as declared": **the declaration replaces the guess, not a
fact.** `fit::text_reading` settles it per file from one pass over the bytes
(`stream::byte_census`), before anything is framed: nothing for a workbook or JSON
(`sample::guess_format`, the dispatch the sniffer uses); UTF-16 keeps its detection; valid UTF-8
with non-ASCII bytes is read as UTF-8 with a shown note (`sniff::is_encoding_exception_note`) —
so a pile that moved to UTF-8 one year reads under one declaration, and nothing becomes
mojibake; anything else is read as declared, and **refused** (`FitError::Declared`, which never
reaches the model) when its bytes are not text in that encoding (`stream::first_malformed`), when
`utf-8` is declared over a file that is not, or when a UTF-8 byte order mark opens a file that
is not valid UTF-8 (the executor's decoder obeys the mark over any label). The result travels
as `sniff::FrameOpts { sniff, declared }` — internal, so `SniffOpts` keeps its one public field —
through `sniff_framed`, `sniff_text_block`, `region_frame` and `frame_blocks`; the sample is
decoded with it (`sample::build_as`), since a wrong multi-byte guess can eat a delimiter, and
`sniff::apply_declared` writes it into the spec (a model's frame included) with a note
beginning `sniff::ENCODING_DECLARED` and the declared label. That note is how `fit_pile` sees a
declaration that changed or was retracted in a plan that still conforms: a tool-written text
plan whose note names another declaration than the target's, or none, is planned again. The
multi-byte review reason is dropped only when the spec reads exactly the declared encoding
(`fit::review_reasons_for`). `conform` reports `Mismatch::Encoding` for a text extraction whose
encoding is unset or is neither the declared one nor UTF-8/UTF-16 — which of the latter a member
is, only its bytes say, and conformance reads none; so a sidecar hand-edited to `utf-8` over a
legacy file conforms and reads with U+FFFD and the executor's warning, as it always did. `draft`
never writes it. `tests/encoding.rs`.

**A target can declare `format`, twice over (2026-12-11).** The study's `tweet_json.txt` needed
a sidecar for the format of the file and again for the format of its timestamp. **The file:**
`WITH (format = 'json' | 'delimited')` — `Target::format` (`target::FileFormat`), hashed only
when set, `'ndjson'`/`'csv'` refused (document or lines is read from the file). It replaces
`sample::guess_format`'s reading of the file *name* for every member that is not a workbook;
a workbook is still known by its name. `fit::file_format(path, target)` is the one answer, and
everything on the fit path that asked `guess_format` asks it: `sniff_draft` and
`fit_with_model` (which set `sample.format` after `build_as`), `text_reading` (so `encoding`
says nothing about a declared JSON file) and `region_read_hint` (which takes the target now:
declared JSON is never split at blank lines). `profile` and `draft` do not — neither is handed
a target. `conform` reports `Mismatch::FileFormat` for a non-Excel extraction of the other
kind (Json against everything else), and every plan of a non-workbook member made under a
declaration carries the note `sniff::FORMAT_DECLARED` + label, added in `fit_one_frame`; as
for `encoding`, `fit_pile` re-plans a tool-written plan whose note names another declaration
than the target's, or none. **The column:** `OPTIONS(format = '<strftime>')` on DATE/TIMESTAMP,
repeatable (a list cannot be comma-separated: `'%b %d, %Y'`) — `TargetColumn::formats`. The
stance, chosen over "one more candidate": **declared layouts replace the built-in lists**, so
the declaration is enforceable — `conform` reports `Mismatch::Format` for a column read with a
layout not listed (null-fills exempt), which is also what re-plans tdy's sidecars when the
list changes; retraction is the other direction, and `fit_pile` re-plans a tool-written plan
with a layout neither built in nor declared (`fit::undeclared_format`). `fit::dated` runs
`pick_format` over the declared layouts (ambiguity and `date_order` exactly as for built-in
ones), notes the reading, asks no review, and on failure names a built-in layout that reads
the values. `target::check_strftime` validates at parse by writing one instant with the layout
and building a column from it with `engine::build_column_at`, and refuses `%s` (epoch's), `%Z`
(skipped by chrono: a zone name read in the declared offset), `%z` off a zoned TIMESTAMP (the
executor would store UTC instants in a column that claims wall clock), `%y` without
`year_pivot` and `year_pivot` with no `%y` layout, and `format` beside `epoch`. An undeclared
date gap now ends with `fit::layout_hint`. `tests/format.rs`. `results/paired/rerun.py` re-ran both
waves on this build (SUMMARY's re-run section): every recorded comparison comes out as recorded,
and `loans`, `billboard` and the two tweet tables no longer need their sidecars.

**A target column can be the member's name (2026-12-11).** `OPTIONS(from = 'file_name' |
'file_stem' | 'sheet', pattern = '…')` — `TargetColumn::source` (`target::FromFile`), hashed only
when set. It is its own field, not a third `Wide`: everything that asks `tc.from` asks about the
wide pair. `fit_one_frame` never binds such a column to the file: `fit::named_column` computes
the value with `engine::source_value` (factored out of the `source_name` arm, so planner and
executor cannot differ), refuses a name the pattern does not match or takes nothing from, a file
whose header holds the declared name (`source_name` may only add), and `'sheet'` on a plan that
names no sheet, types the one value with `type_for`, and the plan gets a `Transform::SourceName`
appended after the unpivot and the null fills, a `ColumnSpec` with `source: None` (as a null fill
has — which is what keeps `gate_regions`' "binds a declared column" from counting it), and a note
holding `fit::FROM_NAME`. **No review**: the transform never carried one, the value being derived.
`binds_by_name` and `Target::names_a_column` do not count such a column, and a target of only
such columns is refused at parse. `conform` reports `Mismatch::Source` unless the spec makes the
column with exactly the declared part and pattern, which re-plans tdy's sidecars when it changes;
retraction is `fit::undeclared_source` in `fit_pile` (tdy writes `source_name` only under a
declaration). `report::magnitude_profile` drops such columns from the magnitude check — a branch
number per file is not a unit. The pile report shows `year<-the file name`
(`SourceBinding::from_name`). A plan with `source_name` is not streamed (`stream::can_stream`),
so a large text member under this declaration is materialised; streaming it is the open cost.
`'path'` and `'region'` stay sidecar-only. `tests/source_column.rs`.

**A list item may hold a comma (2026-12-11).** `matches`, `keys`, `na_values`, `files` and
`exclude` go through one splitter, `target::split_list`: an item that begins with `"` is a
quoted item, read as a CSV field (kept as written, outer spaces included, `""` for a quote);
an unclosed quote, text after the closing quote and an empty quoted item are refused at parse,
since a lenient reading would be a different list from the one written. A `"` elsewhere in an
item stays an ordinary character (`Rohr 12"`), so every list written before reads as it did
except an item with a leading `"`. Whoever writes a list uses `target::list_item` /
`list_literal` (which also doubles `'`): `draft` for `matches` and `files` — it split a comma
header into two wrong spellings before, and an apostrophe broke its SQL — `--propose`'s
pasteable line, and the workbench's `add_match`, which still refuses a quote or a newline
because it finds the option's string by its quotes. `target_hash` hashes items one by one, so
nothing there changed. `tests/list_options.rs`.
