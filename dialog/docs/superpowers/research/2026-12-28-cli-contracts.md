# The command-line contracts of zenity, qarma and kdialog

Date: 2026-12-28. Three catalogues, one per program, each made by reading its source
(`~/widgets/zenity`, `~/widgets/qarma`, `~/widgets/kdialog`) and, where marked, by running the
installed program. They are what `rustop-dialog`'s three front-ends must match; the design is in
[the spec](../specs/2026-12-28-rustop-dialog-design.md). Each catalogue ends with what its author
did not check: treat an unchecked item as a claim to verify, not as a fact.

Versions: the zenity source is 4.4.beta and the installed zenity is 4.2.2; the kdialog source is
27.03.70 and the installed kdialog is 26.12.0; qarma (1.1.0) is not installed and was never built.

---

# zenity CLI contract

Source: `/home/matt/widgets/zenity`, version string `4.4.beta` (meson.build). Citations are `src/<file>:line`.

**Evidence tags**
- [T] = I also ran it on the installed `/usr/bin/zenity`, which is **4.2.2**, not this source tree.
- [G] = from my knowledge of GLib/GTK, not from this repo and not tested.
- Untagged = read from the source.

Differences between 4.2.2 and this tree are listed in section 10.

---
## 1. Modes and options

Types: S = string, I = int, B = flag with no argument, S* = repeatable, F = filename. "Accepted" below also covers options shared between groups.

| Mode | Mode-specific options (default) |
|---|---|
| `--info` `--warning` `--error` | `--text` S, `--icon` S, `--no-wrap` B, `--no-markup` B, `--ellipsize` B |
| `--question` | same five, plus `--default-cancel` B, `--switch` B (drops Yes/No; needs `--extra-button`) |
| `--entry` | `--text` S, `--entry-text` S, `--hide-text` B, **positional args = combo choices** |
| `--password` | `--username` B, `--text` S (since 4.4) |
| `--file-selection` | `--filename` F, `--multiple` B, `--directory` B, `--save` B, `--separator` S (`\|`), `--file-filter` S*, `--confirm-overwrite` B (deprecated no-op, warns) |
| `--list` | `--text` S, `--column` S*, `--checklist` B, `--radiolist` B, `--imagelist` B, `--separator` S (`\|`), `--multiple` B, `--editable` B, `--print-column` S (`1`, or `2` with check/radio), `--hide-column` S, `--hide-header` B, `--mid-search` B (deprecated no-op, warns), **positional args = cells** |
| `--progress` | `--text` S, `--percentage` I (0), `--pulsate` B, `--auto-close` B, `--auto-kill` B, `--no-cancel` B, `--time-remaining` B |
| `--scale` | `--text` S, `--value` I (0), `--min-value` I (0), `--max-value` I (100), `--step` I (1), `--print-partial` B, `--hide-value` B |
| `--calendar` | `--text` S, `--day` I, `--month` I (1-12), `--year` I (each defaults to today), `--date-format` S (locale `D_FMT`; en_US gives `02/03/2024` [T]) |
| `--color-selection` | `--color` S, `--show-palette` B |
| `--text-info` | `--filename` F, `--editable` B, `--font` S (Pango description), `--checkbox` S, `--auto-scroll` B, `--no-wrap` B. Only in webkit builds (off by default): `--html` B, `--no-interaction` B, `--url` S |
| `--notification` | `--text` S, `--icon` S, `--listen` B, `--hint` S* (deprecated no-op, warns) |
| `--forms` | `--add-entry` S*, `--add-password` S*, `--add-multiline-entry` S* (since 4.2), `--add-calendar` S*, `--add-list` S*, `--list-values` S*, `--column-values` S*, `--add-combo` S*, `--combo-values` S*, `--show-header` B, `--text` S, `--separator` S (`\|`), `--forms-date-format` S (locale `D_FMT`) |
| `--about` | opens an About window, exit 0 when closed |
| `--version` | prints the version and `\n`, exit 0 |

- `--html` on the installed build is an unknown option, so 255 [T].
- **`--forms-date-format`** is declared as `date-format` in the `forms` group (option.c:1020) and is reached through GOption's `--<group>-<option>` prefix alias. Plain `--date-format` binds to calendar, so `--forms --date-format=%F` fails with `--date-format is not supported for this dialog`, 255 [T].
- The same prefix alias works for any option not flagged NOALIAS: `--entry-entry-text` is accepted, `--calendar-text` is not [T].

## 2. General options

| Option | Type, default | Effect |
|---|---|---|
| `--title` | S | Replaces the window title **and** the visible heading (util.c:541) |
| `--width`, `--height` | I, -1 | Default window size. For info/question/warning/error/progress, width also sets the label width. Never applied to password, color or file |
| `--timeout` | I seconds, -1 | Only active if > 0 |
| `--ok-label` | S | Relabels OK/Yes |
| `--cancel-label` | S | Relabels Cancel/No. **Rejected (255) for info, warning, error and file-selection** (option.c:2352) [T: info, file-selection] |
| `--extra-button` | S* | Appended after the standard buttons |
| `--modal` | B | Hint; harmless |
| `--app-id` | S | Since 4.4; an invalid id only warns |
| `--attach` | I | Deprecated no-op; warns if nonzero |
| `--window-icon`, `--icon-name` | S | Hidden, deprecated; warn, then act as `--icon` (option.c:1457-1466) |

- **Rejected as unknown (255) [T]:** `--image`, `--display`, `--name`, `--class`, `--gtk-version`.
- `--icon` value: an existing path is loaded as a file, otherwise it is a theme icon name (util.c:66). It has an effect only in the four message dialogs and in non-listen notifications.
- Deprecation text, stderr only, dialog still runs [T]:
  - `Warning: --window-icon is deprecated and will be removed in a future version of zenity; Treating as --icon.` (same wording for `--icon-name`)
  - `Warning: --attach is deprecated and will be removed in a future version of zenity. Ignoring.` (same for `--confirm-overwrite`, `--hint`, `--mid-search`)

### Parser rules
- `--opt value` and `--opt=value` both work. No abbreviations (`--vers` fails [T]). For repeated scalars, the last wins [G].
- Ints use base-0 parsing: `0x10` and `010` (octal) are accepted. **`08`, `1.5`, `abc` and an empty value are errors, 255** [T].
- `--info=foo` (a value on a flag) is accepted [T].
- Options and positionals may be mixed. Positionals are ignored outside entry and list.
- `--` ends options. If a later positional starts with `-`, the `--` itself is **kept** and becomes the first cell: `--list --column=A -- -x y` gives `--` as row 1 [T]. This looks like a bug; stripping it is probably better.

### Options used in the wrong mode
Exit 255 with `--X is not supported for this dialog`:
- `--day --month --year --date-format`
- `--entry-text --hide-text`
- `--directory --save --file-filter`
- `--column --checklist --radiolist --imagelist --print-column --hide-column --hide-header --mid-search`
- `--listen`
- `--pulsate --percentage`(≠0)` --auto-close --auto-kill --no-cancel --time-remaining`
- `--font`, `--color --show-palette`, `--username`
- `--list-values --column-values --combo-values --show-header`
- `--separator`(≠`|`, outside list/file/forms), `--multiple`(outside file/list), `--editable`(outside text-info/list), `--filename`(outside file/text-info)
- `--text` with `--about`/`--version`
- `--no-wrap` (outside message/text-info) and `--ellipsize` (outside message). These two print literally `--(null) is not supported for this dialog` [T]

**Silently ignored** in the wrong mode: `--text` (file-selection, color, text-info), `--icon`, `--no-markup`, `--default-cancel`, `--checkbox`, `--auto-scroll`, all scale options, all `--add-*`.

## 3. Output and exit codes

| Result | Default | Env override (first match, `atoi`) |
|---|---|---|
| OK | 0 | `ZENITY_OK`, `DIALOG_OK` |
| Cancel/No | 1 | `ZENITY_CANCEL`, `DIALOG_CANCEL` |
| Esc / window closed | 1 | `ZENITY_ESC`, `DIALOG_ESC` |
| Extra button | 1 | `ZENITY_EXTRA`, `DIALOG_EXTRA` |
| Timeout | 5 | `ZENITY_TIMEOUT`, `DIALOG_TIMEOUT` |
| Runtime error | 255 (-1), but see section 9 | `ZENITY_ERROR`, `DIALOG_ERROR` |

(util.c:45-61, 231-293.) Option-parse errors always `exit(-1)` = 255, with no override.

**Extra button:** prints its label exactly as passed (underscores included) plus `\n`, never the dialog's data, and exits EXTRA (util.h:78). With default codes, a script tells it from Cancel only by stdout.

| Mode | stdout on OK | On timeout |
|---|---|---|
| info/warning/error/question | nothing | nothing, 5 |
| entry | `text\n` (empty gives `\n`) | **prints the same as OK**, 5 |
| password | `pass\n`; with `--username`: `user\|pass\n` (always `\|`) | nothing, 5 |
| file-selection | `path\n`; multiple: paths joined by separator, then `\n` | nothing, 5 |
| list | selected cells joined by separator, then `\n`; **nothing at all if nothing is selected**, still exit 0 | **prints**, 5 |
| progress | nothing | nothing, 5 |
| scale | `%.0f\n`; `--print-partial` also prints `N\n` on every change | **prints**, 5 |
| calendar | formatted date + `\n` | **prints**, 5 |
| color | `rgb(R,G,B)\n`, or `rgba(R,G,B,A)\n` when not opaque; R/G/B 0-255 [G] | nothing, 5 |
| text-info | buffer **only with `--editable`**, raw, **no newline added** | **prints** (if editable), 5 |
| forms | fields joined by separator + `\n` | **prints**, 5 |

Cancel, Esc and close print nothing (apart from earlier `--print-partial` lines).

**Esc/close mapping**
- Message-style dialogs and color use the ESC code.
- text-info uses the CANCEL code in this tree (text.c:488-512).
- file-selection uses CANCEL for any dismissal (fileselection.c:194, 222).
- These only differ if the env vars are set.

**notification**

| Invocation | Behaviour |
|---|---|
| `--text` | sends it and exits 0 at once |
| no `--text`, no `--listen` | silent exit 1 (notification.c:244) |
| with `--timeout=N` | waits; click = OK, otherwise 5 |

Text is unescaped, then split at the first newline into title and body. No markup.

## 4. Stdin protocols

### `--progress` (progress.c:120-292), line-based

| Line | Effect |
|---|---|
| starts with `#` | rest is trimmed, unescaped, and set as the label **with markup** |
| `pulsate:false` (value case-insensitive) | stop pulsing, restore the last percentage |
| `pulsate:<anything else>` | start pulsing |
| `pulsate` without a colon | ignored |
| first char is a digit | percentage, clamped 0-100; decimals allowed (`.` or `,`) |
| anything else (leading space, `-`, text) | ignored |

- The number parser skips non-digits instead of stopping: `50%` = 50, but `5/10` = 510, clamped to 100, so it completes.
- A number does not stop pulsing.
- **OK is disabled until 100% or EOF.** At 100% it is enabled and becomes the default.
- **EOF:** bar jumps to 100%, pulsing stops, Cancel is disabled, OK is enabled. With `--auto-close` it exits 0, even if 100 was never sent.
- `--auto-close`: no OK button; exits 0 at 100% or EOF. `--no-cancel`: no Cancel button and no close control.
- `--auto-kill`: sends SIGHUP to the parent, **only on the Cancel button**, not Esc/close/timeout (progress.c:444).
- `--time-remaining`: a line below the bar, `Time remaining: H:MM:SS`; blank at ≤0 or ≥100.
- `--auto-close --percentage=100`: stderr `Combining the options --auto-close and --percentage=100 is not supported.`, exit 255 [T].

### `--list`
Reads stdin only when there are no positional cells. One **cell** per line, trailing whitespace stripped, and rows appear as they arrive (I saw slow batches add rows live [T]). A partial last row is shown.

### `--text-info`
Reads stdin whenever `--filename` is absent, appending live. Invalid UTF-8 is decoded as ISO-8859-1. `--auto-scroll` follows the end.

With `--filename`, an unreadable file gives a warning and an empty dialog, not an exit.

### `--notification --listen`
Lines are `command: value`; the command is case-insensitive.

| Command | Effect |
|---|---|
| `message`, `tooltip` | both send a notification |
| `icon` | sets the icon for later messages |
| `visible` | accepted, ignored |
| no colon | stderr `Could not parse command from stdin` |
| unknown | warning, continues |

`--text` and `--icon` are ignored here. **It does not exit on EOF** (notification.c:205); it runs until killed or `--timeout`.

## 5. `--list`

**Cells**
- Cells fill rows left to right, N = number of `--column`. From **argv, an incomplete last row is dropped** (tree.c:213); from stdin it is kept.
- Check/radio: column 1 is the state, checked only if it equals `true` case-insensitively. If several radio rows are TRUE, the last wins [T].
- Imagelist: column 1 is an image file path.
- Cells and headers are literal: no markup, no escapes.

**Selection**
- Plain list, single: the **first row is preselected**, so OK right away prints it [T, via timeout]. With `--multiple`, nothing is preselected and OK prints nothing [T].
- Plain/image: Enter or double-click on a row = OK. Check/radio: a single click anywhere on the row toggles it.
- Typing opens a filter over all cells' text (GtkStringFilter default, so case-insensitive substring [G]). Clicking a header sorts.

**Printing**
- `--print-column`: comma-separated 1-based indexes, order and repeats respected (`2,1` gives `b|a` [T]), or `ALL` (any case). Invalid or out-of-range indexes are dropped; if none remain, nothing prints.
- Default column is 1, or 2 for check/radio. `ALL` skips the state column for check/radio (tree.c:484) but includes the image path for imagelist.
- Printing column 1 of a checklist explicitly gives the original text (`TRUE`), not the current state.
- Rows and columns are flattened into one list with the same separator everywhere.
- `--separator` **is** unescaped here, so `'\n'` works [T].
- Plain lists print only visible rows in displayed order. Check/radio print **all** checked rows, including filtered-out ones, in original order.
- `--hide-column` (comma list) only hides; the column still consumes a cell and can be printed [T].
- `--editable` makes every non-toggle, non-image cell editable, and edited text is what prints.

**Sanity errors: stderr, exit 0** (section 9)
- `No column titles specified for List dialog.`
- `Insufficient columns specified for List dialog (at least 2 are required for --checklist or --radiolist).`
- `You should use only one List dialog type.`

## 6. `--file-selection` (fileselection.c:47-173)

**Mode choice**

| Flags | Result |
|---|---|
| `--multiple --directory` | multiple folders |
| `--multiple` | multiple files (`--save` ignored) |
| `--save` | save (`--directory` ignored) |
| `--directory` | one folder |
| none | one file |

**`--filename`** (path, relative path or URI)
- Ends in `/`: open that folder, no name.
- Contains a directory: open the parent and preset the basename.
- Bare name: preset the name only, folder unchanged.
- Nonexistent names are fine.

**Output:** absolute local paths. `--separator` is **literal here, not unescaped**: `'\n'` prints backslash-n. Real newlines (`$'\n'`) work.

**`--file-filter`**
- `Name | *.a *.b`: split at the first `|`, name trimmed, patterns split on spaces.
- Without `|`, the whole string is both the name and the pattern list.
- Repeat for several filters; the first is initial [G].
- Matching is by case-sensitive glob [G].

**Overwrite:** `--confirm-overwrite` only warns. The GTK save dialog always asks itself [G], so do the same.

**`--extra-button`:** stderr `Warning: the --extra-button option for --file-selection is deprecated and will be removed in a future version of zenity. Ignoring.`

## 7. `--forms`

Fields appear and print in command-line order: label left, control right.

| Field | Printed value |
|---|---|
| entry, password | text |
| multiline-entry | raw text, embedded newlines included |
| calendar | date in `--forms-date-format`; starts at today |
| combo | selected string; first item preselected; a single space if nothing is selected |
| list | all cells of the selected row joined by `,`; single select |

- The separator goes between fields only, and is **not** unescaped.
- `--combo-values='a|b|c'`: the Nth one belongs to the Nth `--add-combo`. A combo without values is broken in zenity; show an empty one.
- `--list-values='1|2|3|4'`: Nth to Nth `--add-list`, wrapped by column count.
- `--column-values='A|B'`: Nth to Nth, **falling back to the first** if there are fewer (forms.c:76). If absent, one column named `column`.
- Headers are hidden unless `--show-header`.
- List preselection varied on 4.2.2: row 1 printed when the list was the only field, an empty field when it came after others [T]. This tree uses the same view as `--list`, which should preselect row 1; I did not run it.

Verified: entry + combo + list + calendar printed `|x||2026-12-28` [T].

## 8. Text handling

| Text | Escapes | Markup | `_` mnemonic |
|---|---|---|---|
| message `--text` | yes | yes | no |
| message `--text` + `--no-markup` | **no** | no | no |
| progress, scale, calendar, list, forms `--text` | yes | yes | no |
| entry `--text` | yes | **no** | yes |
| password `--text` | no | no | no |
| notification `--text` | yes | no | no |
| progress `#` lines | yes | yes | no |
| `--title`, `--entry-text`, `--checkbox`, cells, headers, form labels | no | no | no |
| button labels | no | no | yes |

- Escapes are `g_strcompress`: `\n \t \r \b \f \v`, octal `\NNN`; any other `\x` becomes `x` [G].
- Markup is Pango plus `<a href>` [G]. Invalid markup (e.g. a bare `&`) makes GTK warn on stderr and not apply the text [G]. Falling back to literal text would be kinder.
- Message text is selectable.

| Mode | Default heading | Default text | Buttons | Size |
|---|---|---|---|---|
| info | Information | All updates are complete. | OK | natural |
| warning | Warning | Are you sure you want to proceed? | OK | natural, fixed |
| error | Error | An error has occurred. | OK | natural |
| question | Question | Are you sure you want to proceed? | No, Yes (default Yes; `--default-cancel` = No) | natural |
| entry | Add a new entry | _Enter new text: | Cancel, OK | natural |
| password | none | Type your password / Type your username and password; field labels `Username:` `Password:` | Cancel, OK | natural, fixed |
| list | Select items from the list | Select items from the list below. | Cancel, OK | 480x320 |
| scale | Adjust the scale value | Adjust the scale value | Cancel, OK | 300x100 |
| calendar | Calendar selection | Select a date from below. | Cancel, OK | natural |
| progress | Progress | Running... | Cancel, OK | natural |
| forms | none | Forms dialog (bold) | Cancel, OK | natural |
| text-info | Text View | - | Cancel, OK | 300x400 |
| file, color | toolkit default | - | toolkit default | toolkit default |

Default icons: `dialog-information`, `-warning`, `-error`, `-question`, `-password`. Enter = OK in entry and password.

## 9. Surprises scripts can depend on

**Startup and errors**
1. **No mode:** stderr `You must specify a dialog type. See 'zenity --help' for details`, exit 255 [T: code].
2. **Any parse error** (unknown option, bad int, missing value) prints exactly `This option is not available. Please see --help for all possible usages.`, exit 255 [T]. The real GLib error is never shown. `--switch` without `--extra-button` gives the same message [T].
3. **Two modes:** `Two or more dialog options specified`, 255 [T].
4. `--help`, `-h`, `-?`, `--help-all`, `--help-<group>` print to stdout, exit 0. Groups: general, calendar, entry, error, info, file-selection, list, notification, progress, question, warning, scale, text-info, color-selection, password, forms, misc.
5. `--version` prints the bare number (`4.2.2\n` on the installed one [T]). Scripts may parse the major version, so print a plain 4.x string.
6. **Some errors exit 0, not 255.** The scale checks (`Maximum value must be greater than minimum value.`, `Value out of range.`) and the three list sanity errors set an exit code that is never used. Result: no window, stderr text, exit 0 [T: both scale checks, two of the list ones]. Decide whether to copy this; 255 is the evident intent.
7. No display: a GTK warning and exit 1 [T].

**Dialog behaviour**

8. **Entry combo:** choices = `--entry-text` (first, preselected) + positionals. It is a combo only when the total is > 1. A **single positional without `--entry-text` is ignored**, leaving a plain empty entry [T]. Two positionals without `--entry-text` start blank [T]. The combo is editable, and `--hide-text` has no effect on it.
9. Calendar with an invalid date: stderr `Invalid date provided. Falling back to today's date.`, and it continues.
10. `--color` accepts CSS-style names, hex, `rgb()` and `rgba()` [G]; invalid values are silently ignored. `--show-palette` starts on the palette, otherwise the editor.
11. text-info `--checkbox`: OK stays disabled until ticked. Cancel and OK are both shown even when read-only.
12. `--question --switch` shows only the extra buttons.
13. Dates use `g_date_time_format` (strftime-like).

## 10. Installed 4.2.2 vs this tree

| Area | 4.2.2 | This tree |
|---|---|---|
| `--file-selection --ok-label` | rejected, 255 [T] | accepted |
| `--app-id`; `--password --text` | first is unknown [T]; second ignored | supported |
| `--directory --save` | directory wins | save wins |
| `--filename=dir/name` when not saving | opens the folder only | also presets the name |
| forms `--column-values` | broken for 2+ (reads `--list-values`) | fixed |
| forms list as the **last** field | cells joined with nothing (`12`) [T] | `1,2` |
| message width | wraps at 60 chars | no cap |

Follow this tree in each case; it accepts more and fixes the bugs.

## Not checked
- I did not click through any dialog. Button, Esc, extra-button and progress-stdin behaviour is from source; [T] output was mostly captured through `--timeout`.
- Never run: file picker, notifications, webkit options, `--auto-kill`, and Esc under `--progress --no-cancel` (the source does not block it explicitly).
- This source tree was not built.
- My GUI probes used the shared private agent desktop while another agent was testing kdialog there. I sent no input, but I did switch window focus a few times and closed my own two terminals. If that agent has an odd kdialog Esc/focus result, have it re-run.

Skipped: help text beyond the group names and translations. Main risk: the [G] items (glob case, colour format, invalid markup) are worth one quick check each before you rely on them.

---

# Qarma: external contract and differences from zenity

Sources and evidence:
- `Q:` = /home/matt/widgets/qarma/Qarma.cpp (HEAD 374e4f7, Nov 2026, self-reports 1.1.0).
- Zenity comparison is against /home/matt/widgets/zenity/src (4.4.beta source). The installed zenity is 4.2.2.
- qarma is not installed and I did not build it (read-only task). Items tagged **[Qt-tested]** were reproduced with equivalent widget code in PySide6 6.12.1 on the offscreen platform. Items tagged **[inferred]** come from reading only.

## 0. What matters most for the design
1. **`--dmenu` does not exist** anywhere in the source. The nearest thing is `--dzen`, a dzen2-like label.
2. **Current-zenity options qarma lacks**: `--extra-button`, `--switch`, `--icon`, `--app-id`, `--password --text`, positional `--entry` dropdown values, stdin `pulsate:`, and the `ZENITY_*`/`DIALOG_*` exit-code env vars. Implement these from zenity.
3. **Date patterns conflict.** Qarma uses Qt patterns (`yyyy-MM-dd`), zenity uses strftime (`%Y-%m-%d`). In qarma `%Y-%m-%d` prints `%Y-%m-%9` [Qt-tested]. Suggestion: a pattern containing `%` is strftime, otherwise Qt.
4. **Colour output conflicts.** Qarma prints `#rrggbb`, zenity prints `rgb(r,g,b)`/`rgba(...)`. Choose by argv[0].
5. **Several qarma behaviours are plain bugs** (section 7). Follow zenity there.

## 1. Modes and options

### General (stripped before mode parsing, valid in every mode; Q:628-674)
| Option | Arg | Notes |
|---|---|---|
| `--title` | str | |
| `--window-icon` | name or path | Window icon only: theme lookup, then file (Q:379-384) |
| `--width`, `--height` | uint | Negative or non-numeric is an error |
| `--timeout` | uint seconds | `0` fires immediately (Q:650-652); zenity ignores ≤0 |
| `--ok-label`, `--cancel-label` | str | Empty string **hides** the button (Q:385-399). See the question bug in section 7 |
| `--modal` | flag | |
| `--attach` | uint window id | X11 transient-for only. Zenity 4: deprecated no-op |
| `--class`, `--name` | str | |
| **`--pos`** | `[+-]x[(+-)y]` | QARMA-ONLY. Negative is measured from right/bottom (Q:347-354) |
| **`--popup`** | flag | QARMA-ONLY, frameless popup. Affects only calendar, password, list, scale, text-info, forms. Calendar also loses its buttons, so double-click accepts (Q:676, 714-717) |

### Per mode
| Mode | Options (default) | Qarma-only | Zenity options missing or no-op |
|---|---|---|---|
| `--calendar` | `--text`; `--day --month --year` uint (today, month 1-12); `--date-format` Qt pattern (locale short) | double-click accepts | strftime unsupported |
| `--entry` | `--text --entry-text --hide-text` | `--values=a\|b\|c` (editable combo); `--int=N`; `--float=X` | extra positional args as dropdown values are ignored |
| `--password` | `--username` | `--prompt=TEXT` ("Enter password"). Ignored if it comes after `--username`, because parsing breaks there (Q:758-762) | `--text` ignored |
| `--info --warning --error --question` | `--text --icon-name --no-wrap --no-markup --ellipsize --default-cancel` | `--selectable-labels` | `--icon`, `--switch` ignored. `--ellipsize` just means wrap. `--default-cancel` is accepted but has no effect |
| `--file-selection` | `--filename --multiple --directory --save --separator` (`\|`) `--file-filter` (repeatable) `--confirm-overwrite` | `--preview-images=SIZE` (px, max 1024) | `--multiple` + `--directory`: last flag wins. `--confirm-overwrite` is inverted (section 7) |
| `--list` | `--text --column`(rep) `--checklist --radiolist --imagelist --separator`(`\|`) `--multiple --editable --print-column --hide-column --hide-header` | `--mid-search` is **live**: adds a filter box (case-insensitive, column 1). Zenity: no-op, but always shows a search entry | comma lists in `--print-column`/`--hide-column` unsupported. `--hide-column` is repeatable, one int each |
| `--notification` | `--text --listen --hint=k:v:k:v` | `--selectable-labels` (fallback dialog only) | `--icon` ignored. `--hint` works in qarma, is a no-op in zenity 4 |
| `--progress` | `--text --percentage --pulsate --auto-close --auto-kill --no-cancel --time-remaining` | - | `--time-remaining` appears only as a **tooltip** (Q:1314-1323) and is absent from `--help` |
| `--scale` | `--text --value`(0) `--min-value`(0) `--max-value`(100) `--step`(1) `--print-partial --hide-value` | - | no range validation; zenity errors if min≥max or value is out of range |
| `--text-info` | `--filename --editable --font --checkbox --auto-scroll --html --no-interaction --url` | `--plain` (stops HTML autodetection for `--filename`) | - |
| `--color-selection` | `--color` (name or #hex) | `--custom-palette=file.gpl` (max 48 colours) | `--show-palette`: stderr warning only |
| **`--font-selection`** | - | `--type=vector,bitmap,fixed,variable`; `--pattern` (`%1-%2:%3:%4` = family, size, weight, slant); `--sample` | whole mode is qarma-only |
| `--forms` | see below | see below | |
| **`--dzen`** | - | `-fg -bg -fn -ta l\|c\|r -sa l\|c\|r -l N -u -p [sec] -x -y -w` | whole mode is qarma-only |

Notes:
- `--print-partial`, `--hide-value`, `--html`, `--url` and `--no-interaction` are **not** qarma extensions; they are zenity options. Zenity's html/url options are compiled only with WebKitGTK, which is off by default (meson.options:1).
- `--html` forces read-only.
- `--url` runs `curl -L -s URL`, and works without `--html` despite the help text (Q:1593-1599).

**Forms** (Q:1738-1839)
- Shared with zenity: `--add-entry --add-password --add-multiline-entry --add-calendar --add-list --list-values --column-values --add-combo --combo-values --show-header --text --separator --forms-date-format`.
- Qarma-only: `--add-checkbox=LABEL`, `--entry-value=TEXT`, `--combo-default=VAL`, `--combo-free-entry`, `--tooltip=TEXT` (applies to the previous field).
- **Binding differs.** Qarma binds by position:
  - `--combo-values` and `--entry-value` go to the preceding field if it is unfilled, otherwise to the next one.
  - `--list-values`, `--column-values` and `--show-header` are committed when the next `--add-list` (or the end) is reached.
- Zenity matches the Nth values to the Nth widget, and `--show-header` is global. The two agree for the usual "`--add-X` immediately followed by its values" style.
- In zenity the date option is declared as `date-format` in the forms group. The installed binary's help shows it as `--forms-date-format`, so the public name matches qarma.

## 2. Stdout and exit codes

### Output (all end with `\n`)
| Mode | Qarma | Zenity difference |
|---|---|---|
| calendar | formatted date | strftime / locale D_FMT |
| entry | text; `--int` → `%d`; `--float` → 2 decimals with a `.` | - |
| password | `pass` or `user\|pass` | same |
| file | paths joined by separator | same |
| list | cells joined by separator; **nothing selected prints an empty line** (Q:597) | prints nothing when empty |
| list `--print-column=ALL` | columns within a row joined by **TAB**, rows by separator; `ALL` is case-sensitive (Q:569, 576-584) | everything joined by separator; case-insensitive |
| check/radio list | default prints column 2; `ALL` skips column 1 | same default |
| scale | integer; `--print-partial` prints each change on its own line, then the final value | same |
| text-info | only with `--editable`: text + `\n` | **no** trailing newline added |
| color | `#rrggbb` lowercase | `rgb()`/`rgba()` |
| font | pattern, e.g. `Sans-12:medium:roman` | n/a |
| forms | fields joined by separator; checkbox is `true`/`false`; list row cells concatenated with **no** separator (Q:431-437) | list cells joined by `,` |
| messages, progress, notification, dzen | nothing | - |

### Exit codes
| Event | Qarma | Zenity |
|---|---|---|
| OK / Yes | 0 | 0 |
| Cancel / No / Esc / window close (including Esc or close on `--info`) | 1 | 1 |
| **Timeout** | **1 on Qt 6** [Qt-tested]: `quit()` closes the dialog, which rejects it. Code intent, and probably Qt 5, is 0. No output | **5**, and prints the current value for calendar, entry, list, scale, forms, text-info |
| Extra button | unsupported | prints label, exit 1 |
| Bad numeric argument | `Error: ...` on **stdout**, exit 1 (Q:415-420) | stderr, exit 255 |
| No arguments | help on stdout, exit 1 | stderr, 255 |
| **No recognised mode** (`qarma --foo`, `--about`) | silent, **exit 0** (Q:295-298) | stderr, 255 |
| `--progress --auto-close` at 100% | intended 0; an equivalent Qt 6 dialog gave **1** [Qt-tested]. Use 0 | 0 |

- `--auto-kill` sends **SIGTERM** to the parent on any non-accept (Q:464-466). Zenity sends SIGHUP on Cancel only.
- Ctrl+Return / Ctrl+Enter accepts any dialog (Q:323-329).

## 3. Stdin protocols
- **progress** (always read):
  - `#text` sets the label.
  - Otherwise the **leading digits** are the percentage, capped at 100: `50.7` → 50. `-5`, `abc` and empty lines are ignored (Q:1297-1306). Zenity accepts decimals.
  - 100 **or EOF** finishes. With auto-close it quits after 250 ms; otherwise Cancel turns into "Ok", which exits 0. `--no-cancel` hides the button only until then.
  - A later value below 100 restores Cancel (Q:1310-1313).
  - With `--pulsate`, EOF ends the pulse. `pulsate:true|false` lines are unsupported.
- **list**: read only when there are no positional values. One cell per line, filled row by row; empty lines become empty cells. `readAll()` probably blocks until EOF, so no streaming [inferred].
- **text-info**: read only without `--filename`/`--url`; appended as plain text, or HTML with `--html`. `--auto-scroll` animates to the end.
- **notification `--listen`**: `cmd:value`, split at the first `:`.
  - `message` and `tooltip` both send a notification, replacing the previous one by id. The value is not trimmed.
  - `hints:` sets hints.
  - `icon:` and `visible:` work only in the non-DBus fallback; otherwise a stderr warning.
  - Commands are case-sensitive (zenity: case-insensitive and trims).
  - **It does not exit on EOF** (Q:1268-1276).
- **dzen**: first line is the header, later lines scroll in a body of `-l N` lines. `-u` updates header and body together. EOF quits immediately; `-p` persists forever, `-p N` for N seconds (Q:1964-1968).

**Notification over DBus** (Q:1181-1196): app name `Qarma`, icon always `dialog-information`, expire_timeout always 0 (`--timeout` is never passed on), hints are all strings.
- Summary = whole message if under 32 characters, otherwise the first 25 + `...`. Body = full message.
- Non-listen mode exits 0 at once.
- Zenity instead splits text at the first `\n` into title and body.

## 4. Acting as zenity
- `qarma-zenity/` contains only a PKGBUILD: a **symlink `/usr/bin/zenity` → `/usr/bin/qarma`**, with provides/conflicts/replaces `zenity` and package version 1000.0.0. There is no wrapper script.
- argv[0] **ending in `zenity`** (Q:197) changes exactly two things:
  - `--version` prints **`4.2.1`** instead of `1.1.0` (Q:80-81, 287). Bare number, exit 0, honoured only if no mode flag precedes it.
  - `--text` escapes are interpreted (section 6).
- argv[0] **ending in `-askpass`** (Q:200-202): password dialog titled "Enter Password", prompt = all args joined by spaces, prints the password. The package installs `qarma-askpass`. With no args it prints help and exits 1. Worth supporting for SSH_ASKPASS/SUDO_ASKPASS.
- Usage text and the default window title use the invoked basename.

## 5. Argument parsing
- `--opt=value` splits at the first `=`; `--opt value` is equivalent. This applies to **every** token starting with `--`, including values and list cells, so `--text "--a=b"` breaks (Q:204-215). GOption takes the next token verbatim.
- No abbreviations, no `--` terminator. In list mode a literal `--` becomes a cell; GOption strips it.
- Unknown `--options`: `unspecific argument --x` on stderr, then continue. **In `--list`, unknown options and their values become cells** (Q:1148-1149). Zenity exits 255 on unknown or wrong-mode options.
- First mode flag wins; zenity rejects two modes.
- Integer arguments accept `0x` hex and leading-zero octal (base 0, Q:626).
- **Help**: any argument equal to `-h` or starting with `--help`, even in a value position, prints help on stdout and exits 0 (Q:2258-2269). Forms: `--help`, `--help-all`, `--help-general`, `--help-<mode>`, `--help-misc`, `--help-qt`. Unknown category prints usage. Row format: `  %-53s%s`.
- **Env vars**: qarma reads none itself. It *sets* `RESOURCE_NAME` for `--name` (Q:231). `WINDOWID` is not read. Qt reads its own (`QT_QPA_PLATFORM` etc.) and also takes its own flags such as `--style X`.
- **`--attach`** calls the X11 native interface with no null check (Q:400-410), so it likely crashes on Wayland [inferred]. Accept and ignore it, or use it as a parent hint.
- `--class` sets the application name, `--name` the X11 WM_CLASS instance.
- **State file** (`QSettings("qarma")`, normally `~/.config/qarma.conf`): file-dialog bookmarks, detail/list view, custom palette.

## 6. Appearance, text and icons
- **Sizes**: no fixed defaults; natural size, with `--width`/`--height` overriding one axis each. Message dialogs treat them as approximate and will not shrink below natural width at ≤500 px. Zenity defaults: list 480x320, text-info 300x200, scale 300x100.
- **Titles**: none per mode; falls back to the program basename.

| Default text | Qarma | Zenity |
|---|---|---|
| info | empty | All updates are complete. |
| warning, question | empty | Are you sure you want to proceed? |
| error | empty | An error has occurred. |
| entry | empty | Enter new text: |
| calendar | none | Select a date from below. |
| list | empty | Select items from the list below. |
| progress | empty | Running... |
| scale | Enter a value | Adjust the scale value |
| password | Enter password (plus Enter username) | Type your password |

- **Buttons**: question Yes/No; info/warning/error OK only; the rest OK/Cancel (toolkit defaults for file, colour, font). `--checkbox` in text-info disables OK until ticked.
- **Message icon**: `--icon-name` tries a file path, then the theme, at 64 px; otherwise the standard severity icon (Q:795-801, 824-827).
- **Escapes** (`labelText`, Q:1974-2006), **only when invoked as `*zenity`**: `\\`, `\n`, `\r` → line break, `\t` → 3 nbsp, `\NNN` octal; other backslashes dropped. As plain `qarma`, no escape processing.
  - Applied to: messages, entry, list, progress (and `#` lines), scale, forms, fallback notification.
  - Not applied to: calendar text, password prompt, DBus notifications, separators.
- **Separator escapes**: qarma never interprets them. Zenity does for `--list` (`--separator='\n'`), but not for file-selection or forms.
- **Markup**: Qt rich text (HTML subset), not Pango; Pango `<span foreground=...>` is not translated. Message text is always rich text unless `--no-markup`, so **real newlines collapse to spaces** [Qt-tested]. Zenity preserves them.
- `--no-markup` is order-dependent: it must precede `--text` (Q:794, 806).
- **File filters**: `Name | *.a *.b`, or bare patterns.
- **`--filename`**: a path ending in `/.` sets the directory; anything else is selected as a file.

## 7. Qarma bugs: do not copy
1. **Plain `--list` prints column 2 by default** (Q:567), so a one-column list prints an empty line. Introduced by 2aab617. Zenity prints column 1.
2. `--ok-label`/`--cancel-label` are ignored on `--question`, because the code looks up Ok/Cancel but the buttons are Yes/No [lookup Qt-tested]. `--ok-label` is likewise ignored on the non-native file dialog. `--default-cancel` fails for the same reason: Yes stays default.
3. `--confirm-overwrite` **disables** the overwrite prompt, which is otherwise on (Q:986, 1015). Always confirm.
4. Forms `--add-multiline-entry` always outputs an empty string (`value()` has no text-edit case, Q:424-448).
5. Font weight on Qt 6 is always `black`; the thresholds assume the Qt 5 scale (Q:532-537).
6. `--entry --float` uses DBL_MIN as its minimum, so it rejects zero and negatives (Q:741).
7. `--font "Monospace 12"` is treated wholly as a family name (Q:1560).
8. Check cells: any non-empty string except `false`/`0` counts as checked; zenity only accepts `true`, case-insensitively. Radiolists do not enforce a single initial selection.
9. Double-clicking a list row does not accept; zenity's `activated` handler does.

## Not checked / risk
- No qarma binary was run. The timeout and auto-close codes come from equivalent Qt 6 widgets, and Wayland `--attach` and stdin blocking are inferred.
- Where zenity and qarma conflict, I suggest zenity semantics by default and qarma-only output (Qt dates, `#rrggbb`, TAB-joined `ALL`) only when argv[0] is `qarma`.

---

# kdialog command-line contract

**Sources.** Source tree: `/home/matt/widgets/kdialog` (27.03.70). Items marked [V] I also ran against the installed `/usr/sbin/kdialog` 26.12.0 (kwidgetsaddons 6.33, `QT_QPA_PLATFORMTHEME=kde`). Everything else is read from source. `K:` = `src/kdialog.cpp`, `W:` = `src/widgets.cpp`, `U:` = `src/utils.cpp`, `H:` = `src/kdialog_progress_helper.cpp`, `P:` = `src/progressdialog.cpp`.

## Five things most likely to be got wrong
1. **Esc or window close on any message box exits 2**, including `--yesno`, `--msgbox`, `--error` and `--warningcontinuecancel`. Clicking No, or Cancel in warningcontinuecancel, exits 1. [V for Esc; K:523]
2. **The `:label` remembered-directory form is not implemented.** It opens the cwd with the literal filename `:label`. [V]
3. **`pattern|Description` is not paired.** Every `|` becomes a newline, so the description turns into its own bogus filter entry. [V]
4. **Missing or unreadable file for `--textbox`, `--imgbox` or `--imginputbox` exits 0** with no dialog (`return -1` from a bool function). [V; W:106-109, 140-143, 153-156]
5. **After Cancel, the progress helper exits.** `wasCancelled` then fails with "Service does not exist" and never returns `true`. [V]

## Parsing rules
- `--opt value` and `--opt=value` both work [V]. Giving `=value` to a flag is an error: `kdialog: Unexpected value after '--slider'.`, rc 1 [V].
- An option takes the next argument verbatim, even if it starts with `-` (`--yesno -foo`, `--menu --title`) [V].
- Options and positionals may be interleaved [V]. `--` ends options.
- Negative positionals need `--`: `--slider t -5 5 1` gives `Unknown option '5'.`, rc 1. `--slider -- t -5 5 1` works [V].
- Only the first value is attached to the option. All later arguments ("init", "details", timeout, items) are ordinary positionals, whatever `--help` implies.
- Single-dash long options are rejected: `-title` gives `kdialog: Unknown options: t, i, t, l, e.`, rc 1 [V].
- A repeated option uses its last value (Qt behaviour, not run).
- If several modes are given, the first in this order wins (K:391-1019): yesno, yesnocancel, warningyesno, warningcontinuecancel, warningyesnocancel, sorry, detailedsorry, error, detailederror, msgbox, inputbox, password, newpassword, passivepopup, textbox, imgbox, imginputbox, textinputbox, combobox, menu, checklist, radiolist, getopenfilename/getopenurl, getsavefilename/getsaveurl, getexistingdirectory, geticon, progressbar, getcolor, slider, calendar.

## 1 and 3. Modes, stdout, exit codes
Notation: `↵` = newline, "esc" = backslash escapes processed (section 7). "Cancel" includes Esc and window close unless noted.

### Message boxes (never print to stdout)
| Mode | Buttons | Exit codes |
|---|---|---|
| `--yesno T`, `--warningyesno T` | Yes, No | 0, 1; Esc/close 2 |
| `--yesnocancel T`, `--warningyesnocancel T` | Yes, No, Cancel | 0, 1, 2; Esc 2 |
| `--warningcontinuecancel T` | Continue, Cancel | 0, **1**; Esc 2 |
| `--msgbox T`, `--sorry T`, `--error T` | OK | 0; Esc 2 |
| `--detailedsorry T details`, `--detailederror T details` | OK, plus expandable details | 0; Esc 2 |

- Icons: question for yesno and yesnocancel; warning for warning* and *sorry; critical for *error; information for msgbox.
- `details` is used for **any** message box when there is **exactly one** positional (K:461). With 0 or 2+ it is silently ignored.
- T and details are both esc.

### Other modes
| Mode and positionals | stdout on accept (rc 0) | On cancel (rc 1) |
|---|---|---|
| `--inputbox T [init]` | `text↵` | prints `↵` |
| `--password T` | `pw↵` | prints `↵` |
| `--newpassword T` (entry plus verify) | `pw↵` | prints `↵` |
| `--textbox FILE [W H]` (`-` = stdin; OK only) | nothing | nothing |
| `--imgbox FILE` (OK only) | nothing | nothing |
| `--imginputbox FILE [T]` (OK only) | `text↵` | prints `↵` |
| `--textinputbox T [init [W H]]` (OK only) | `text↵` | **still prints the current text** `↵` [V] |
| `--combobox T item...` | `item↵` | prints `↵` |
| `--menu T tag item [tag item]...` | `tag↵` | nothing |
| `--checklist T tag item on\|off ...` | see below | nothing |
| `--radiolist T tag item on\|off ...` | `tag↵` | prints `↵` |
| `--passivepopup T [seconds]` | nothing; rc 0 | n/a |
| `--getopenfilename [start [filter]]` | `path↵` | nothing |
| `--getopenurl [start [filter]]` | `url↵` | nothing |
| `--getsavefilename [start [filter]]` | `path↵` | nothing |
| `--getsaveurl [start [filter]]` | `url↵` | nothing |
| `--getexistingdirectory [start]` | `path↵` (a URL if remote) | nothing |
| `--geticon [group] [context]` | `icon-name↵` | nothing |
| `--progressbar T [total]` | `org.kde.kdialog-PID /ProgressDialog↵` | n/a (section 4) |
| `--getcolor` | `#rrggbb↵` lowercase, or per `--format` | nothing |
| `--slider T min max step` (exactly 4) | `int↵` | nothing |
| `--calendar T` | `date↵` | nothing |

### Per-mode details
- **checklist** [V]
  - Default output is one line with each tag double-quoted and a **trailing space**: `"a" "c d" ↵`. Embedded quotes are not escaped (W:309).
  - With `--separate-output`: one raw tag per line, no quotes.
  - Nothing selected prints nothing at all, not even a newline, rc 0.
  - Only the exact lowercase string `on` selects (W:291). Incomplete trailing triples are ignored. Order is list order.
- **radiolist** [V]: the last `on` wins. With all `off`, the first row became current on focus, so plain Enter returned the first tag.
- **menu** [V]: shows items only, prints the tag. `--default` matches **item text**, not the tag. With no default, Enter returned the first tag.
- **combobox** [V]: prints the item text itself; there are no tags. Without `--default`, or when it does not match, the box starts blank, and OK prints an empty line with rc 0.
- **textbox**: W and H are honoured only with exactly 2 positionals. stdin is read to EOF before the window appears.
- **textinputbox**: default size 400x200. W and H need 3+ positionals (init first).
- **slider**: starts at min. `step` sets the tick interval and keyboard step; it does not snap the result.
- **calendar**: default format `ddd MMM d yyyy`, e.g. `Mon Dec 28 2026` [V]. `--default` is parsed with the active `--dateformat` (K:1029).
- **getcolor**: without `--default`, the initial colour comes from the clipboard if it holds a colour (K:945).
- **geticon**: takes no option value, so the group is always unset. **The first positional is the context**, despite the help text (K:854-857). Contexts: Action, Application, Device, FileSystem, MimeType, Animation, Category, Emblem, Emote, International, Place, StatusIcon, plus plurals Devices, MimeTypes, FileSystems, Applications, Actions. Anything else means Any.
- **passivepopup** (K:103-153, 559-585)
  - Sends `org.freedesktop.Notifications.Notify` with app_name `kdialog`, replaces_id 0, icon = `--icon` or `dialog-information`, summary = title, body = T, no actions, no hints.
  - Timeout is seconds x 1000. Missing, 0 or non-numeric becomes 10000 ms; negative becomes -1.
  - It returns as soon as the notification is sent.
  - With no notification server it shows nothing and blocks forever. I would not copy that.

## 2. Modifiers
| Option | Affects |
|---|---|
| `--title T` | All. Empty or absent becomes `KDialog`, so the coded fallbacks "Open", "Save As", "Select Directory" and "Choose Color" never appear (K:338) |
| `--ok-label` | msgbox, sorry, error and detailed* only |
| `--yes-label`, `--no-label` | yesno, yesnocancel, warningyesno, warningyesnocancel |
| `--cancel-label` | yesnocancel, warningyesnocancel, warningcontinuecancel only |
| `--continue-label` | warningcontinuecancel only |
| `--default` | combobox, menu, getcolor, calendar |
| `--multiple` | getopenfilename, getopenurl |
| `--separate-output` | checklist; getopen* only together with `--multiple` |
| `--format F` | getcolor |
| `--dateformat F` | calendar, both output and `--default` (Qt tokens) |
| `--dontagain file:entry` | message boxes only |
| `--icon NAME` | window icon (fallback `system-run`); also the passivepopup icon. It does not change the icon inside message boxes |
| `--attach ID`, `--embed ID` | first dialog shown; `--attach` wins. `--embed` is hidden from help |
| `--print-winid` | first dialog shown |
| `--geometry G` | every mode except passivepopup and progressbar |

- Input-type dialogs **ignore all the label options**.
- `--alpha` does not exist: `Unknown option 'alpha'.`, rc 1 [V].
- Labels accept `&` as a mnemonic marker, as the defaults `&Yes` and `&No` do.

**`--format`** (K:957-992): all `*` characters are stripped first, then the string must contain exactly 3 printf conversions.
- Integer conversions (`diouxX`) receive 0-255 values. Float conversions (`efgEFG`) receive 0.0-1.0.
- `%d,%d,%d` gives `255,128,0`; `%f %f %f` gives `1.000000 0.501961 0.000000` [V].
- Any other count prints `Invalid format pattern↵` on **stdout**, rc 0 [V].

## 4. `--progressbar T [total]`
- kdialog spawns `kdialog_progress_helper`, waits for its bus name, prints one line, then exits 0. This took about 100 ms [V]. Helper launch failure: message on stderr, rc 1.
- The printed line is `org.kde.kdialog-<helper PID> /ProgressDialog`, on the session bus. Scripts use it unquoted as two qdbus arguments.
- The helper detaches and points stdin, stdout and stderr at `/dev/null`. This is essential, otherwise `$(kdialog --progressbar ...)` hangs (H:24-30).
- `total` is honoured only with exactly one positional, otherwise 100 [V].

Interface `org.kde.kdialog.ProgressDialog` (`src/org.kde.kdialog.ProgressDialog.xml`):

| Member | Signature | Behaviour |
|---|---|---|
| `value` | property i, read/write | Starts at **-1**. A value above maximum was ignored (9 of 6 left it at 6) [V] |
| `maximum` | property i, read/write | |
| `autoClose` | property b, read/write | Default false. **Has no effect**: set true and driven to maximum, the dialog stayed open [V] |
| `setLabelText` | method (s) | No escape processing |
| `showCancelButton` | method (b) | Button label "Cancel" |
| `wasCancelled` | method, returns b | |
| `close` | method | Helper exits, bus name disappears [V] |

- Scripts use three call styles, so implement standard Introspectable and Properties support:
  - `qdbus $ref value 3` and `qdbus $ref value` (qdbus maps these to Properties after introspection)
  - `qdbus $ref org.kde.kdialog.ProgressDialog.setLabelText "x"`
  - `qdbus $ref org.freedesktop.DBus.Properties.Set org.kde.kdialog.ProgressDialog value 3` (and `.Get`)
- **Lifetime:** the helper lives until `close`, Cancel or window close. Reaching maximum does not end it. It does not watch the calling script, so an aborted script leaves the window behind.
- **Cancel:** the shipped `tests/progresscanceldemo` loops while the reply equals `"false"`, so a vanished service ends it. If you keep the service alive briefly returning `true`, both `= true` and `!= false` scripts work, but that departs from the original.
- `--geometry`, `--icon`, `--attach` and `--print-winid` are not forwarded; only text, title and total are (K:913-920).
- The initial text is unescaped twice, once in kdialog and once in the helper (K:910, H:47).

## 5. `--dontagain file:entry`
- Must split on `:` into exactly 2 non-empty parts. Otherwise it is silently ignored apart from a debug message, and the dialog shows normally [V].
- `file` is a KConfig name relative to `~/.config`, or an absolute path [V both].
- Group `[Notification Messages]`, key = entry. This is ordinary KDE INI.

Short-circuit exit codes when the key is already stored, no dialog shown [V]:

| Stored | yesno, yesnocancel, msgbox (and the other two-action/OK boxes) | warningcontinuecancel |
|---|---|---|
| `true` | 0 | dialog is shown |
| `false` | **1** | 0 |
| empty or missing | dialog is shown | dialog is shown |

What gets saved, only if the "Do not ask again" checkbox is ticked (K:507-521):
- warningcontinuecancel: saved only on Continue, as `false`.
- All others: Yes saves `true`, anything else except the Cancel button saves `false`.
- Consequence: **OK on `--msgbox` or `--error` saves `false`, so later runs exit 1**. Esc is also saved, as "No".
- I confirmed the read side by running it. The written `true`/`false` values are inferred from the source plus an existing KDE config, because I did not write any config.

## 6. File dialogs
**startDir** goes through `QUrl::fromUserInput` with no working directory (K:730). I ran the URL conversions separately in PySide6.

| Form | Result |
|---|---|
| absent, `.`, `..`, `./x`, `~`, `~/Documents` | Invalid URL, so it falls back. `.` opened the cwd [V]; the others are expected to do the same. `~` is not expanded |
| `/existing/dir` | Opens it |
| `/dir/file.txt` | Opens `/dir`, name preset to `file.txt` [V] |
| `/no/such/dir` | Opens the parent, name preset to `dir` |
| `foo.txt`, `sub/dir` | Treated as `http://foo.txt`: broken remote location, empty name [V for foo.txt] |
| `:label` | cwd with the filename `:label` [V] |
| `file:///...`, `sftp://...` | Used as URLs |

Resolving relative paths and `~` against cwd and home would be a strict improvement. Treating `:label` as "no start dir" is also safer than copying it.

**Filter** is the second positional, so it needs a startDir. It is esc.
- Contains `*`: a name filter. `|` becomes a newline, and each line is a separate entry, first one active. `'*.cpp *.cc |C++ files|*.h|Headers'` showed four entries: `*.cpp *.cc`, `C++ files`, `*.h`, `Headers` [V]. Qt-style `Images (*.png *.jpg)` and `;;` separators should also work (Qt behaviour, not run).
- No `*`: space-separated MIME types, shown by description, e.g. `PNG image` [V].
- For real scripts, parsing `patterns|Description` as a pair gives what authors intend and does not change stdout.
- The save dialog has an "Automatically select filename extension" box, ticked when a filter is set. It rewrote `new.txt` to `new.png` under an `image/png` filter [V]. This is the KDE dialog's behaviour, not kdialog's.

**Output**

| Case | Format |
|---|---|
| single | `path↵` |
| `--multiple` | paths separated by spaces with a **trailing space**, then `↵`. **No quoting**, so names with spaces are ambiguous (K:162-165) |
| `--multiple --separate-output` | one per line |
| `*url` modes | `file:///...`. Mostly decoded: spaces stay raw, while `%`, `#` and `?` are percent-encoded |

- The trailing space applies even when only one file is chosen with `--multiple`.
- `getsavefilename` also adds the file to recent documents.
- It never creates the file. Overwrite confirmation belongs to the dialog.

## 7. Text handling
- **Escapes** (U:46-76): `\n` becomes a newline and `\\` becomes a backslash. Any other `\x` is kept literally with a stderr warning. A trailing `\` is kept.
- **Escaped:** the prompt text of every mode, details, the imginputbox text, the textinputbox init, and filters.
- **Not escaped:** title, labels, the **inputbox init** (`a\nb` came back unchanged [V]), list tags and items, `--default`, and file names.
- **Rich text:** auto-detected in message boxes and labels. `<b>` rendered bold, and in rich text a `\n` **collapses to a space** [V]. Links are allowed in message boxes. `--textbox` lines should auto-detect HTML too. `--password` word-wraps, so newlines become spaces (K:544).
- **Encoding:** the current locale, UTF-8 in practice.

## 8. Window options
- **`--attach` / `--embed`:** the handle is a string passed on as given, applied to the first dialog only. An X11 window ID or a Wayland exported handle is the intended input. I did not test that it takes effect.
- **`--print-winid`:** prints `winId: <decimal>↵` on **stdout before the result** when the first dialog is shown [V]. Scripts must strip it. On Wayland the number is meaningless (`94557682021904`). It does not cover passivepopup or progressbar.
- **`--geometry`:** X11 format `[=][WxH][{+-}X{+-}Y]`. Negative offsets measure from the right or bottom edge. A malformed value is not rejected [V]. With only `WxH` the position is uninitialised (U:29-40); with only an offset the size is.

## 9. Everything else a replacement needs
| Case | stdout / stderr | rc |
|---|---|---|
| `--version`, `-v` | stdout `kdialog 26.12.0` | 0 |
| `--help`, `-h`, `--help-all`, `--author`, `--license` | stdout | 0 |
| No mode, or only stray positionals | full help on stdout | **0** |
| Unknown option | stderr `kdialog: Unknown option 'bogus'.` | 1 |
| Missing value | stderr `kdialog: Missing value after '--yesno'.` | 1 |
| Too few arguments | stderr, lines below | **255** |

All rows [V]. Scripts may parse the version, so keep the `kdialog X.Y.Z` shape. `--version` wins even alongside a mode. `--desktopfile <name>` is accepted. `--platform`, `--style`, `--caption` and `--passwordbox` are rejected as unknown.

Exact syntax errors:
```
Syntax: --combobox <text> item [item] ...
Syntax: --menu text tag item [tag item] ...
Syntax: --checklist text tag item on/off [tag item on/off] ...
Syntax: --radiolist text tag item on/off [tag item on/off] ...
Syntax: --slider <text> <min> <max> <step>
```
Minimum positionals: combobox 1, menu 2, checklist 3, radiolist 3, slider exactly 4.

- `--imginputbox` on a missing file also prints an empty line (rc 0) [V].
- `src/dialog-compat.txt` is an old wish list of `dialog`/`Xdialog` options, not supported behaviour.

## Not checked, and one side effect
- **Not run:** accepting a file dialog (output formats come from source), clicking No/Cancel buttons, saving `--dontagain`, password dialogs, and geticon output.
- **Side effect:** opening and cancelling kdialog's file dialogs updated `/home/matt/.local/state/kdialogstaterc`, which is normal kdialog state. No source files changed.
- **Main risk:** the installed binary is 26.12.0 and the source is 27.03.70. I did not diff the two versions.

