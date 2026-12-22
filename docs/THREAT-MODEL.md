# Threat model

Everything Heseb is handed is assumed to be hostile: the description may come
from an AI agent that was taken over, the data from a customer, the workbook
from an e-mail. The goal is that Heseb itself does nothing but turn input into
one file, that it ends in bounded time, and that the file holds no surprise
for whoever opens it that Heseb could have seen.

## What is worth protecting

- The computer Heseb runs on: its files, its network, its memory and time.
- The data in the workbook. It must not leave through a formula or a link that
  nobody wanted.
- The person who opens the file, and the program that opens it.
- Right numbers. A wrong result that looks right does harm without any attack.
- The file that stood in the place of the output.

## Who is trusted

| Party | Trust |
|---|---|
| Description, instructions, data, CSV | **None.** |
| Pictures handed over | **None.** Their format and size are checked, their content is passed on |
| Existing workbook or template | **None** for Heseb. What it already holds is kept, so whoever opens the result trusts it as before |
| Whoever calls Heseb | Full trust: chooses the files, the limits and the password |
| A program that builds Heseb in as a library | The same as whoever calls Heseb; it hands over bytes and limits, and gets bytes back |
| Excel and other programs | Outside of Heseb. They ask before they run macros or fetch data, as far as they do |
| Dependencies | Trusted at the versions in the lock file |

Heseb has no server, no accounts, no settings and no state. It reads the files
the caller names, and writes one. The library works on bytes in memory and
opens no files at all.

## Threats

✅ controlled and tested, ◐ partly, ☐ open.

### The computer Heseb runs on

| ID | Threat | Control | Test | Status |
|---|---|---|---|---|
| H1 | Input makes Heseb run something | There is nothing that runs input: no scripts, no macros, no processes. Formulas are calculated by Heseb's own functions | by construction | ✅ |
| H2 | Input makes Heseb read files or ask the network | No code for the network. A picture is named, and the name is looked up among those handed over, never opened as a path | `pictures_are_handed_over_by_name` | ✅ |
| H3 | A huge or deeply nested description | Bounds for bytes, depth and every kind of thing, checked before the work is done. Sheets and rows are counted, and the memory for objects added up, before anything is made of them; a review got a gigabyte out of 3 MB before | `input_size_and_depth`, `counts_are_bounded`, `long_texts_over_ranges_are_bounded`, `short_rows_and_objects_are_counted_first` | ◐ bounded, but the largest input takes about 4 GB; see H12 |
| H4 | Data that unfolds: repeats over repeats, huge CSV tables | The bounds of `medu-template` for everything filled in; data is read as it comes in and counted | `data_is_read_as_it_comes_in`, `data_of_odd_shapes_is_bounded`, `odd_data_takes_little` | ✅ |
| H5 | Formulas that calculate without end, or deep into themselves | One budget of steps for all formulas, bounds for arrays and depth, circles are found first. A review found `LCM` without an end and work on large arrays that was not counted; another small formulas that held gigabytes: now the arrays that wait for each other are counted together, ten million cells at most. Pivot tables that read each other are filled in rounds, and these, the passes over formulas and the sorting of rows share the one budget | `rounds_and_passes_share_the_budget`,  `arrays_held_at_once_are_bounded`, `functions_in_functions_do_not_exhaust_the_stack`, `results_that_fill_many_cells_are_bounded`, `names_used_thousands_of_times_are_looked_at_once`, `calculation_is_bounded`, `work_found_in_the_seventeenth_review_is_counted`, by hand `no_function_works_uncounted`, `long_chains_do_not_exhaust_the_stack`, `formulas_that_go_deep_into_themselves`, `whole_columns_are_counted` | ✅ |
| H5a | One short formula with long texts in many rows: hours of comparing, or gigabytes of text. Found by a review and while this was written | Long texts count as steps when they are read, compared, sorted or made, for what was looked at, and also when a number is read from them | `long_texts_count_as_work`, `work_found_in_the_seventeenth_review_is_counted`, `ordinary_work_with_long_texts_is_calculated` | ✅ |
| H6 | Regular expressions that try endlessly, or need much memory | Steps and kept places are bounded; the pattern is measured before it is run | `what_is_not_certain`, `regular_expressions` | ✅ |
| H7 | A small workbook that unpacks to a huge one | Bounds for each part and for all together, counted while unpacking and not by what the file says; the caller sets the largest file and the most bytes unpacked (`workbook_bytes`, `unpacked_bytes`). A part that is read again counts again, and what was unpacked of a part that was refused or is damaged counts too: once the bound is reached nothing more is unpacked, and reading the pivot tables passes that error on. Found by a review: reads that were refused had not been counted, and pivot tables that could not be read were left out without a word, so that one part could be unpacked over and over | `a_file_that_unfolds_without_end_is_stopped`, `what_is_refused_counts_as_unpacked`, `a_damaged_part_counts_as_unpacked`, `a_part_read_again_is_counted_again`, `existing_workbooks_are_bounded_by_the_caller` | ✅ |
| H8 | A small workbook that is *written* as a huge one, by many entries that share the same bytes. Found while this was written: 4 MB became 240 MB | The entries together may not be larger than the file | `parts_that_share_their_bytes_are_refused` | ✅ |
| H9 | Tricks of XML: entities that unfold or name files, endless nesting | No entities but the five of XML, no document type, bounds for depth and attributes | `existing_workbooks_that_are_broken` | ✅ |
| H10 | Work that grows with the file times the changes | Budgets for the work, the new bytes and the copies | `growing_tables_is_bounded`, `putting_rows_in_is_bounded`, `work_by_rows_is_bounded`, `work_on_many_rules_is_bounded` | ✅ |
| H10a | Little asks for much to be added to a workbook: merged cells, tables, pivot tables, slicers with their labels, rules, charts with their copies of the cells, groups of pivot tables by tiny steps, calculated fields that read each other in long chains, timelines | Bounds for how many at a time and in a sheet, for what charts copy, and for the bytes added; up to 10,000 groups of a field, counted with the rows pivot tables touch; up to 64 calculated fields of 8,192 bytes each, no field that reads itself, each worked out once per place and counted; timelines count with pictures and slicers, one per field of a pivot table, and choose days only within the calendar Excel knows, up to the year 9999 | `layout_is_bounded`, `work_on_many_rules_is_bounded`, `counts_are_bounded`, `how_many_are_added_is_bounded`, `pivot_tables_are_bounded` | ✅ |
| H11 | Broken input that crashes | Errors instead of panics, no unsafe code (`forbid`), tests with randomly broken input; numbers of tables, styles and shapes in a file may be as high as they get, and chains of names that go with a sheet end | `numbers_at_their_end`, `chains_of_names_that_go_with_a_sheet`, `letters_that_change_their_length`, `broken_examples_never_panic`, `damaged_workbooks_never_crash`, `damaged_hosts_never_crash`, `damaged_pivots_never_crash`, `damaged_charts_never_crash`, `broken_pictures_never_panic`; fuzzing guided by coverage in `fuzz/` (libFuzzer with the AddressSanitizer: descriptions, formulas, the parts of workbooks, changes, bytes as they are, encrypted files) | ✅ run by hand: about 2.9 million inputs on 2026-12-21, an hour and a half on one core, without a find in Heseb; the crates for ZIP and deflate are not Heseb's, but the fuzzer goes through them |
| H12 | Input within all bounds that is still heavy | The bounds keep it finite, not small: gigabytes of memory and minutes are possible for the largest | | ◐ run it with a limit of memory and time, or set smaller `Limits` |
| H13 | An encrypted file that asks for endless hashing | Up to a million rounds | `a_file_cannot_ask_for_endless_work` | ✅ |

### Files and the screen

| ID | Threat | Control | Test | Status |
|---|---|---|---|---|
| H14 | The old file is lost because writing breaks off. Found while this was written | The new file is written beside it and then takes its place, with the rights of the old one. A file that may not be written stays | `a_file_is_replaced_as_a_whole` | ✅ where a file can be made beside it. Otherwise, and where the file has several names, it is written in place. Access lists and extended attributes of the old file are lost |
| H15 | Somebody plants a link where the file beside it is made | It is only ever made new, never opened | by construction | ✅ |
| H16 | Names of parts such as `../../x` in a workbook lead a program astray that unpacks the result. Found while this was written | Such workbooks are refused, as are parts that are links; targets that leave the file are not followed | `names_of_parts_stay_inside`, `links_are_refused_and_names_cleaned`, `targets_stay_inside_the_package` | ✅ |
| H17 | Characters in the input steer the terminal, or make a line of their own among the messages. Found while this was written | They are written out, in messages and in JSON, and so are those that nobody sees | `nothing_steers_the_terminal` | ✅ |
| H18 | Messages quote the input, and an agent that reads them follows what they say | Long quotes are cut | | ☐ treat the messages as data |

### The file that comes out

| ID | Threat | Control | Test | Status |
|---|---|---|---|---|
| H19 | Text from the data becomes a formula | A text in a cell is stored as a text. In a formula data may only stand between quotation marks, which it cannot leave | `places_in_a_formula`, `texts_with_teeth` | ✅ |
| H19a | The data brings more than texts: a cell with a link, a hidden sheet, a style | An object from the data is refused wherever it would become part of the document | `data_brings_no_parts_of_the_document` | ✅ |
| H19b | The data leads a link of a template elsewhere | In an address a value is written as one part of it; only an address that begins with a placeholder leads where the data says, and only to `https://`, `http://` or `mailto:` | `data_cannot_lead_a_link_astray` | ✅ |
| H20 | Such a text becomes a formula later, when somebody saves the sheet as CSV and opens that | Not in Heseb's hands: the text has to stay what it is | | ☐ |
| H21 | A new formula sends data out when Excel calculates it: `WEBSERVICE`, `IMAGE`, `RTD`, cubes and others. Found while this was written: it was not said | A warning names them, before all others; `--closed`, or `Limits::closed`, refuses them. Both follow the names of a template through all they use, and count the copies made and the rules that hold for more cells where a table or a list grows | `what_reaches_out_is_named`, `what_reaches_out_by_the_template_is_named`, `long_ways_out_are_found`, `formulas_that_reach_out_can_be_refused` | ✅ refusing is the caller's choice |
| H22 | Formulas that start programs: DDE, `CALL`, `EXEC`, other workbooks | Not accepted as formulas | `what_reaches_out_is_named` | ✅ |
| H23 | A link to a file or a program | Only `https`, `http`, `mailto` and places in the workbook; by `HYPERLINK` as in H21 | `names_and_links_are_checked`, `what_reaches_out_is_named` | ✅ a page on the web may still be a trap |
| H24 | A template brings macros, connections, outside links or add-ins along | Every part of a changed workbook is looked through: by its type, its relationships and what it says. With `--closed` the change is refused, with a problem for each; without it they are kept, and there is a warning for each. `inspect` lists them. Heseb runs and follows none | `ways_out_in_other_parts_are_refused_or_named`, `harmless_workbooks_are_not_refused`, `what_a_workbook_brings_along_is_listed` | ◐ what is not known to reach out is not found; refusing is the caller's choice |
| H25 | A formula in a template sends out what is filled in beside it. Found by an independent review: `--closed` looked only at new formulas | With `--closed` a workbook that still holds one after the change is refused, with the cell, name, rule or part; a formula Heseb cannot read or a function it does not know counts as one. Without it there is a warning for each | `what_was_there_before_is_refused_or_named`, `odd_ways_out_are_found_and_harmless_ones_are_not`, `hidden_ways_out_are_found_and_ordinary_workbooks_pass`, `what_reaches_out_is_named`, `formulas_that_run_or_reach_out_are_listed` | ◐ only the ways out that are known are found; refusing is the caller's choice |
| H25a | What reaches out is hidden by its spelling: a comment or CDATA in the middle of a word, an outside target that is said to be inside, a sheet called like a picture, a name called like a function to come, another workbook without square brackets, a part nothing leads to. Found by the sister project djehuti and an independent review | A text in pieces is read as one, everywhere and within the limits; a relationship counts by its type and target; a part is read for what it is, not by its name. With `--closed`, what Heseb does not know is refused: functions, kinds of relationships, links without a target | `formulas_in_pieces_are_read_whole`, `relationships_out_of_the_file_are_found`, `names_encodings_and_spellings_hide_nothing`, `texts_put_together_stay_sound_and_bounded`, `what_looks_harmless_at_first_is_found`, `what_the_review_of_closed_found` | ◐ spellings nobody has thought of may remain |
| H26 | Wrong results | What is uncertain is left to Excel and said so; results are checked against the documentation and other programs. A formula whose stored result Heseb cannot reproduce keeps it. Excel for the Mac orders some signs otherwise and takes some texts for the same that are not: where the result hangs on that, it is left to Excel | `documented_values`, `exact_values`, `as_excel_stored_it`, `as_excel_shows_them`, `cells_next_to_a_result_of_unknown_size_are_not_empty`, `a_result_that_grows_is_not_taken_for_empty`, `numbers_without_end_are_errors`, `several_values`, `what_hangs_on_the_order_of_signs`, `what_is_the_same_on_the_mac`, `sorted_rows_on_sheets_with_umlauts` | ◐ compared by hand with 40,000 results that Excel stored in workbooks of others and with three million numbers as Excel shows them; functions that none of them uses were not |
| H27 | More is in the file than is seen: hidden sheets, the source of a pivot table, data behind charts | None: they are part of the format | | ☐ leave out what nobody may see |
| H27a | A photo tells where and when it was taken, or holds a small copy of what was cut away | Only parts known to be about pixels, colours and the turn are kept of a picture that is put in, and of a colour profile what it says about colours, its name and its licence. Those a template brings along stay as they are | `photos_do_not_say_where_they_were_taken`, `pngs_keep_their_pixels_only`, `gifs_and_bmps_end_where_they_end`, `profiles_tell_about_colours_only` | ✅ |
| H28 | An encrypted file is read or changed without the password | AES-256 with a key from the system's random numbers; a seal over the content is checked before it is opened. Files of Office 2007 and 2010 are opened too, but their form has no seal: a change made to one without the password is not noticed. Heseb writes them again in the current form, with a seal | `what_was_changed_is_not_opened`, `older_files_are_opened`, `broken_older_files_never_panic` | ✅ as strong as the password; ◐ for files of Office 2007 |
| H29 | The password shows up somewhere | It comes from a file, not from the arguments, and is in no message | `workbooks_with_a_password` | ◐ it is not wiped from memory |
| H30 | The protection of a sheet is taken for secrecy | The docs say that it is none | | ✅ |

### The program itself

| ID | Threat | Control | Test | Status |
|---|---|---|---|---|
| H31 | A malicious or faulty dependency | Few of them, a lock file, only crates.io and the template crate of Medu from its repository at a fixed commit (`cargo deny` allows no other git source), `cargo deny` for known faults and licences. The fuzzers and libFuzzer, which is C++, stay out of the workspace | `.github/workflows/dependencies.yml`, for every change and once a week | ◐ it finds only what has been reported; the code of the packages is not read line by line |

### Heseb inside another program

A program such as an agent may build Heseb in as a library
([LIBRARY.md](LIBRARY.md)) and run it in a confined worker of its own. What
Heseb does there is what it does on the command line, without the command
line's files.

| ID | Threat | Control | Test | Status |
|---|---|---|---|---|
| H32 | Heseb reaches into the program around it: its files, network, environment or settings | The library takes and gives bytes only. It reads no environment variables, opens no files and has no code for the network; the clock only for `calc_time`, randomness only in `office-lock`. What it touches is listed in LIBRARY.md, so that a sandbox can forbid the rest | by construction; `pictures_are_handed_over_by_name` | ✅ |
| H33 | Input brings the program around Heseb down | Errors instead of panics, no `unsafe`, fuzzing guided by coverage (H11). Running out of memory still ends the process, as it does in Rust; so does a panic that was not found | H11 | ◐ the program should run Heseb in a worker it can lose |
| H34 | The program cannot bound what Heseb takes for an existing workbook | The caller sets the largest file and the most bytes unpacked (`workbook_bytes`, `unpacked_bytes`) besides every other bound in `Limits` | `existing_workbooks_are_bounded_by_the_caller` | ✅ |
| H34a | The numbers of a chart for another document (`embedded::chart_book`) take far more memory than they are. Found by a review: categories and series were bounded each, but not together, and values that were missing were written out as empty cells | The values (categories times series) and the bytes of text are counted before anything is made; gaps at the end of a row are not written. The largest chart still takes several hundred megabytes (H12) | `what_is_turned_down`, `gaps_at_the_end_of_a_row_are_not_written` | ✅ |
| H35 | A sandbox that allows no threads, or counts them | The writer puts together each sheet in a thread of its own, for new workbooks and for changes that add charts, pivot tables, slicers, shapes, filters or a layout. All of them end before the call returns; LIBRARY.md names it | by construction | ◐ there is no way yet to write without threads |
| H36 | A pinned sister project disappears or changes under its commit | The commit is named in full; a repository written anew gets new commits, which are taken over by hand after a look | a fresh clone is built before it is pushed | ✅ |

## What a hijacked agent can still do

With a description alone it can write any workbook: wrong numbers with a
serious face, a link to a page that lies, hidden sheets. With `--closed` it
cannot make the workbook send anything by itself, nor fill in a workbook that
does, as far as the ways out are known (H24, H25). Without `--closed` it can do both, and warnings say so. It cannot reach a file it was
not handed, nor the network, nor anything outside the output.

## Assumptions

- The caller limits memory and time from outside where hostile input is
  expected, as a sandbox does. The bounds of Heseb are the second line.
- A program that builds Heseb in runs it where the loss of the process is no
  loss of the program, and sets the bounds in `Limits` for what it expects.
- The folder of the output belongs to the caller.
- A file from outside is looked at with `inspect` before it is used as a
  template.
