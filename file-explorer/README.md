# file-explorer

The desktop's file manager, which the launcher calls **Files**: three views of a folder, tabs and split view, a
preview and Quick Look, search, the Trash, and copying, moving and renaming with progress, questions and Undo. It is
what "Show in folder" of other programs opens, and what a folder opens in.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/list-dark.png"><img alt="A folder as a list, with the sidebar at the left and the preview of the selected picture at the right" src="docs/screenshots/list-light.png"></picture>

| Icons | Split view, with a copy running |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/icons-dark.png"><img alt="A folder of pictures as icons with thumbnails" src="docs/screenshots/icons-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/split-dark.png"><img alt="Two folders side by side, and under them a copy with its progress, Pause and Cancel" src="docs/screenshots/split-light.png"></picture> |
| **Quick Look** | **Properties** |
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/quick-look-dark.png"><img alt="One picture over the whole window" src="docs/screenshots/quick-look-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/properties-dark.png"><img alt="The Properties sheet: type, location, size, dates, the application it opens with, and permissions" src="docs/screenshots/properties-light.png"></picture> |

## Starting it

```sh
file-explorer                     # Home, or the last tabs (a setting)
file-explorer ~/Downloads /tmp    # each folder in a tab
file-explorer notes.txt           # its folder, with it selected
file-explorer --select ~/Music    # the same for a folder
file-explorer --new-window [PATH] # a window of its own
```

Super+Shift+F starts it in the [Rustop session](../README.md#the-rustop-session). There is one window unless you ask
for another (Ctrl+N, or `--new-window`): a later launch hands its paths to the open window, which shows them in tabs
and comes forward. While you type, drag something or answer a question, what was asked for waits; while you type, the
status row says so. At most 20 folders are opened at once. `--service` is how D-Bus starts it.

## The window

- **Tabs** have a row once there are two. The middle button or × closes one (the × is on the tab shown and on the one
  under the pointer), + opens the folder shown again, and dragging puts them in another order. A right click on a tab
  has **Close**, **Close others** and **Duplicate**; the pointer held over one says its folder, from `~` on.

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/tabs-dark.png"><img alt="Three tabs, and the menu of the second: Close, Close others, Duplicate" src="docs/screenshots/tabs-light.png"></picture>
- **The toolbar**: Back, Forward (hold either, or right-click it, for the history), Up, the location, **New folder**
  (a folder with a plus, in a window 700 px wide or more; it is grey where nothing can be made: Recent, the Trash,
  search results, a folder that can't be written to), the three views (the button of the one shown is filled), Search,
  and **⋯** with everything that has no button.

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/history-dark.png"><img alt="The history under the Back button: Home, Pictures, Lisbon" src="docs/screenshots/history-light.png"></picture>
- **The location** is a row of buttons, one a folder. The arrow after each lists the folders in it, and a right click
  on the last one, the folder shown, has [the folder's own menu](#the-menus). A click beside them, Ctrl+L, or typing
  `/` or `~` turns it into a path field, where Tab completes; where Tab found several, ↓ and ↑ go through them, each
  is put into the field, Enter goes there and Tab completes on from it. After a click or Ctrl+L the whole path is
  selected, written from `~` on, so that what you type takes its place. A path that leads nowhere says so under the
  field ("“~/nope” can't be opened: no such file or directory").

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/location-folders-dark.png"><img alt="The folders of Home, listed under the arrow after it" src="docs/screenshots/location-folders-light.png"></picture>

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/location-field-dark.png"><img alt="The path field with ~/P typed, and under it what Tab found: Pictures/ and Projects/" src="docs/screenshots/location-field-light.png"></picture>
- **The sidebar** (F9): your folders, Recent and the Trash; the bookmarks, which are GTK's and so shared with
  [rustop-dialog](../dialog/README.md)'s file picker and other programs; and the [devices](#devices). Drag its edge to
  make it wider. A right click on a place or a bookmark has **Open in new tab** (a folder of yours and a bookmark also
  **Open in new window**); a bookmark's menu renames or removes it too, and the Trash's has **Empty Trash…**. Drag a
  bookmark to move it.

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/sidebar-menu-dark.png"><img alt="The menu of a bookmark: Open in new tab, Open in new window, Rename, Remove" src="docs/screenshots/sidebar-menu-light.png"></picture>
- **Split view** (F3) puts two folders side by side. The toolbar and the keys act on the one with the focus, whose name
  is in the accent over a line of it; F6 or a click changes that. F3 again closes the other one.
- **The preview pane** (F11) shows the selected file large, or the start of a text, with its facts.
- **The jobs' strip** has a row for each copy, move or other operation that takes longer than a moment.
- **The status row** counts what is shown and selected ("9 of 26 items" while a filter hides some), says what just
  happened, with **Undo** beside it, and has the free space at its right. Counts from 10 000 up are written with
  commas, here and everywhere: "200,000 items".

A window narrower than 900 px has no preview pane and one narrower than 620 px no sidebar; both come back with the
width. The search field folds to its icon, and the list drops columns from the right.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/narrow-dark.png"><img alt="The window 600 px wide: no sidebar, no preview pane, the search field folded to its icon, and fewer columns" src="docs/screenshots/narrow-light.png"></picture>

### The three views

| View | What it shows |
|---|---|
| Icons (Ctrl+1) | Thumbnails or type icons over the names, in five sizes from 48 to 256 px |
| List (Ctrl+2) | A table. Click a heading to sort and again to reverse, drag the lines between headings to change the widths, and right-click a heading to choose columns: Size, Modified, Kind, Created, Permissions, Owner. A search and Recent add Location, Recent adds Used, and the Trash has From and Deleted |
| Columns (Ctrl+3) | A column for each folder on the way, and at the end what is selected: the folder's contents, or the file's preview. ← and → go between them |

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/columns-dark.png"><img alt="The columns: Home, Pictures, Lisbon, and the preview of the selected picture" src="docs/screenshots/columns-light.png"></picture>

A right click on a heading of the list chooses its columns:

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/list-columns-dark.png"><img alt="The menu of the list’s headings, with boxes for Size, Modified, Kind, Created, Permissions and Owner" src="docs/screenshots/list-columns-light.png"></picture>

Names are in natural order (`img2` before `img10`), folders first unless the settings say otherwise. **Group by** in the
menus puts headings between kinds, dates or sizes. Ctrl+H shows hidden files: those whose name starts with a dot, and
those that the folder's `.hidden` file names; shown, they have quieter names and fainter icons. A folder's size is the
number of items in it. What a view has to say instead of items is in its middle: that the folder is empty, is being
read, can't be read and why, or is slow or does not answer.

| Grouped by kind | Hidden files shown |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/groups-dark.png"><img alt="A folder as a list with a heading over each kind: Folders, CSV document, Markdown document and so on" src="docs/screenshots/groups-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/hidden-dark.png"><img alt="The same folder with its hidden folder and file, whose names and icons are fainter" src="docs/screenshots/hidden-light.png"></picture> |

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/unreadable-dark.png"><img alt="In the middle of an empty view: “.drafts” can’t be read: permission denied" src="docs/screenshots/unreadable-light.png"></picture>

In the list **a row is one thing**: a click, a double click, the right button and the middle button anywhere in it
are the item's, and a folder's whole row takes what is dropped on it. Only a press beside the name that then moves is
not the item's: it draws the rectangle that selects. A click counts only if the same row is still under the pointer
when the button is let go (the folder may have been listed anew in between). In the icons and the columns an item is
its icon and its name, and what is beside them is the folder's.

Names in a script that the house font lacks (Japanese, Arabic, Hebrew, Thai and others) are drawn with the system's
fonts, in the order fontconfig gives for `sans`; a font's file is read only once a name needs it.

A folder is read again by itself when something in it changes. One with more than 5 000 entries is put in another order
in the background; the status row says "Sorting…" and the old order stays until then. Two panes can show such a folder
in two orders: read again, each keeps what it showed until its own order is ready.

**A folder that does not answer** (a network mount that hangs) says "This folder is slow to answer" in the middle of
the view after ten seconds: a share far away takes longer than that for a few dozen entries, and its listing still
comes. After a minute it says "This folder does not answer. Reload (F5) asks it again." One that was listed before
keeps what it shows, and the status row says that this may be old. It is not asked again by itself: F5 does that, and
so do going to its tab and the end of a job; but once six readings of one folder have no answer, the next waits until
one of them returns. Pressed soon after the last time, F5 waits its turn: another reading
begins once the last one is ten seconds old, then twenty, forty, and at the most a minute. So wait, or take the mount
away (`umount -l`, as root) and press F5. Once the folder answers it is listed as ever, and the line goes. Meanwhile
opening a file there says "“x” does not answer" after ten seconds, Tab in the path field says it under the field, a
drop into the folder is given up after five ("Nothing was dropped: “x” does not answer"), and everything on other
disks goes on as ever.

**Thumbnails** of pictures are made here, and those of other types by the installed thumbnailers
(`thumbnailers/` in `~/.local/share`, `/usr/share` and the other folders of `XDG_DATA_DIRS`). They are kept in the cache that all programs share. Files over 100 MB (a setting) and files
on network mounts get none, and a picture over 64 MiB never gets one, whatever the setting. An SVG is drawn, for a
thumbnail, the preview and Quick Look, by a second process of the program that may take ten seconds of processor time and a
gigabyte of memory: one that asks for more keeps its type's icon, and Quick Look says that it can't be drawn.

**Quick Look** (Space) covers the window with the selected item: a picture at the window's size, the first 256 kB of a
text, a thumbnailer's picture of anything else, or a folder's size, which is counted as you look. Of a video it is one
frame, and says so under it: nothing plays. ← and → go on to the next item, and so do ↑ and ↓ where there is no long
text for them to scroll, Enter opens it, Space or Escape closes.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/quick-look-text-dark.png"><img alt="Quick Look of a text file: its name, kind and size over the start of the text" src="docs/screenshots/quick-look-text-light.png"></picture>

## Keys

| Key | What it does |
|---|---|
| **Moving around** | |
| Enter, double click | Open: a folder here, a file with its application |
| Ctrl+Enter, middle click on a folder | Open the folder in a new tab |
| Alt+←, Backspace, the mouse's Back button | Back |
| Alt+→, the mouse's Forward button | Forward |
| Alt+↑ | The folder above |
| Alt+Home | Home |
| Ctrl+L, or type `/` or `~` | Type a path; Tab completes, ↓ and ↑ go through what it found |
| F5 | Read the folder again; in a search, search again |
| Escape | Back one level: a name being typed, the path field, the search field, the filter, the search, the selection. It never closes the window |
| **Selecting** | |
| Arrows, Page Up, Page Down, Home, End | Move, and select where you land; with Shift extend the selection; with Ctrl only move |
| Ctrl+Space, or Space after Ctrl and an arrow | Select the focused item, or no longer |
| A letter | The first name that starts with it; letters typed within a second add up |
| Click, Ctrl+click, Shift+click | One, one more or less, a range |
| Drag from an empty spot | Select what the rectangle covers; with Ctrl beside what is selected |
| Ctrl+A, Ctrl+Shift+A | Select all, invert the selection |
| **Finding** | |
| Ctrl+I | Filter: only the names that contain the text; `*` and `?` stand for anything. Escape, or the ✕ in its field, takes it away |
| Ctrl+F | Search this folder and those in it |
| **Files** | |
| F2 | Rename; with several selected, a sheet for all of them |
| Ctrl+X, Ctrl+C, Ctrl+V | Cut, copy, paste |
| Ctrl+Shift+C | Copy the path, as text |
| Ctrl+Shift+D | Duplicate |
| Ctrl+Shift+N | New folder |
| Delete | Move to the Trash |
| Shift+Delete | Delete for good, always asked first |
| Ctrl+Z; Ctrl+Shift+Z or Ctrl+Y | Undo; redo |
| Space | Quick Look |
| Alt+Enter | Properties |
| Shift+F4 | A terminal in this folder |
| Menu, Shift+F10 | The context menu |
| **The window** | |
| Ctrl+1, Ctrl+2, Ctrl+3 | Icons, list, columns |
| Ctrl++, Ctrl+−, Ctrl+0; Ctrl and the wheel | Larger icons, smaller, the usual size |
| Ctrl+H | Show hidden files |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | New tab, close it (the last one closes the window), open a closed one again (the last fifty) |
| Ctrl+Tab, Ctrl+Shift+Tab, Alt+1 … Alt+9 | The next tab, the one before, by number |
| Ctrl+N | New window |
| F3, F6 | Split view, the other pane |
| F9; F11 or Alt+P | The sidebar; the preview pane |
| Ctrl+D | Add the selected folder, else the one shown, to the bookmarks |
| Ctrl+, | Settings |
| Ctrl+Q | Close the window |

In a text field the keys that edit text are the field's (Ctrl+A, C, X, V, Z, the arrows, Delete and so on). In a sheet,
Enter presses the outlined button, which is never one that cannot be taken back, and Escape gives up. Tab goes through
a sheet's boxes and buttons from the left, Shift+Tab back; of a question's buttons the first that Tab reaches is the
one that gives up, and Space or Enter presses the button that Tab is on, whichever it is. That one is then the one that
is outlined. A button that deletes, replaces or stops something is written in red.

Keys are done in the order they were pressed, however fast they come: ↓ and then Delete trashes what the arrow chose.

The filter (Ctrl+I), with the count in the status row:

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/filter-dark.png"><img alt="The filter field over the list with s*.jpg in it, three pictures listed, and “3 of 14 items” in the status row" src="docs/screenshots/filter-light.png"></picture>

**Typing ahead for a name.** What you type right after F2, New folder (by its key, its button or a menu) or New file
goes into that name, also while the thing is still being made; and after Tab into the next item's name, also while the
one before is still being given. While a name is on its way like that (its field is shown or due, a rename is not
listed yet, a new thing is not there yet), **no key is a command** but Escape and Ctrl+Q: what you type is the name's,
waits for its field, or is dropped. Only a key that no text field would keep (F5, Ctrl+L) is still your command, in
its order. After Enter the keys are for no name: what is typed behind it waits until the item is listed under its new
name and is then done as commands, so F2 behind Enter names that item again. What is typed in the same breath behind a
click on New folder (its button, or its entry in a menu) is the new folder's name, as behind its key. Where the button
is greyed a click on it asks for nothing, and what is typed behind it is the list's.

What was typed is **dropped**, and the status row says so and how to end it ("What was typed for the name of “b.txt” is
dropped · pause, click or press Escape"), when the field it was for does not come: the name before it was refused (its
field is there again with the reason, and its name marked), the item is gone, the folder can't be written to, nothing is
selected for F2 to rename, Tab was pressed on the last item, the window lost the keyboard, or it took more than five
seconds ("“Documents” does not answer: what was typed is dropped"). That also holds for what you type within a second
after it failed. From the first key that is dropped all that a name could have in it or is edited with is (letters,
Enter, Tab, Delete, ← and →, Ctrl+W …), until you pause for a second, click, or press Escape (a key pressed again and
again, like Delete, is no pause): nothing is typed blind into another name, and no word becomes commands half-way. A key
that is of no use in a name (↑, ↓, F5, Ctrl+T) is never dropped for one: it does what it always does. Only while the
field of a refused name is there are ↑ and ↓ dropped with the rest.

A click, with any button and wherever it lands, and Escape take back what was planned: the click gives the name being
typed and Escape leaves it as it was, no field opens by itself later, and what still waited is dropped. A click into a
name's field makes the keys that name's. A name that was refused goes as you leave its field, by a click, Escape, ↑ or ↓
after a pause, or a command that leads elsewhere or asks for another name (Ctrl+Shift+N: what you type next is the new
folder's name): the item has its old name, and the status row says so ("“a.txt” was not renamed: “b.txt” is taken").

## The menus

Every entry that has a key says it at its right. A menu that the window is too low for scrolls: its edge fades, with
an arrow, where there is more.

A right click on an item selects it and has what applies to all that is selected:

- **Open**, **Open with ▸** (the applications for it, and **Other…**), and for archives right after it **Extract
  here** and **Extract to…**; for a folder **Open in new tab**, **Open in new window**, **Open in the other pane** and
  **Add to bookmarks**; **Open containing folder** in a search and in Recent; **Quick Look**.
- **Cut, Copy, Copy path**, and for one folder **Paste into folder**. (With a file selected Ctrl+V still pastes into
  the folder shown.)
- **Copy to…, Move to…**, copy or move to the other pane, **E-mail…**, **Print…** (one PDF).
- **Rename**, **Duplicate**, **Make link**, **Compress…**, **New folder with selection**.
- **Move to Trash**, **Delete…**; in the Trash **Restore** and **Delete…**.
- **Properties**.

That menu belongs to what was selected when it opened. If that changes under it (another program removes the file,
or you choose something else), the menu closes and nothing is done; a job that ends meanwhile selects nothing in the
folder under it.

| An item’s menu, with Open with | An archive’s |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/menu-item-dark.png"><img alt="The menu of a picture, and beside Open with the applications for it and Other…" src="docs/screenshots/menu-item-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/menu-archive-dark.png"><img alt="The top of the menu of a zip file: Open, Open with, Extract here, Extract to…, Quick Look" src="docs/screenshots/menu-archive-light.png"></picture> |

**The folder's own menu** has New folder, **New file ▸** (an empty one, or a copy of a file of your Templates folder;
one entry while there are no templates), Paste, Select all, **Select matching…**, **Sort by ▸** (↑ or ↓ is at the key
in use, and choosing that again turns it round), **Group by ▸**, **Open terminal here** and Properties; in the Trash
also **Empty Trash…**. There are three ways to it: a right click on an empty spot of a view, which in the list is the
room under the last row (a list always has a row's height of it, also when it scrolls) and in the icons and columns
also the room beside an item; a right click on the last button of the location; and its Paste, Open terminal here
and Properties are in ⋯ too.

| The folder’s own menu, with the templates of New file | ⋯, with Sort by |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/menu-folder-dark.png"><img alt="The menu of an empty spot: New folder, New file with Empty file and three templates, Paste, Select all, Select matching…, Sort by, Group by, Open terminal here, Properties" src="docs/screenshots/menu-folder-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/menu-more-dark.png"><img alt="The ⋯ menu from New tab to Settings…, and beside Sort by: Name, Size, Modified, Kind" src="docs/screenshots/menu-more-light.png"></picture> |

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/select-matching-dark.png"><img alt="The Select matching sheet with s*.jpg typed" src="docs/screenshots/select-matching-light.png"></picture>

**⋯** in the toolbar, in this order: New tab, New window; New folder, New file ▸, Paste; Undo, Redo; **Select ▸** (All,
Invert, Matching…); **Sort by ▸**, **Group by ▸**, Show hidden files, Filter…, Reload; **Show ▸** (Sidebar, Preview
pane, Split view); Add to bookmarks, Open terminal here, Properties; Settings…. Its entries act on the folder and the
selection as they are when you choose one: its Properties is that of what is selected, if anything is.

## Opening files

A file opens at once with its type's default application. Several selected files are opened together, each application
getting its own; more than ten are asked about first. Several selected folders open in tabs, the first of them shown,
twenty at the most; files selected with them open as well. The desktop's "Open with" dialog comes for **Other…** and for a
type that has no default. Properties shows what a type **opens with**, and **Change…** makes another application the
default; where another list of the session (`rustop-mimeapps.list`, say) names another one for the type, the sheet says
that it does, and that one stays. For a folder there is no such line: what opens folders is set [there](#its-place-in-the-desktop). A type goes by the file's name, and by its first bytes where the name says nothing.

## Copying, moving and the rest

Every operation runs beside the window, which goes on working. Its row in the strip has how far it is, the speed, the
time left, **Pause** and **Cancel**; of Extract and Compress it has the speed and no time, since how much of an
archive was read does not say how long the rest takes. While one runs, sleep is held off, and one that took more than ten seconds and ends
while you are in another window sends a notification. Closing the window while something runs asks first.

- **Nothing half done.** A file is copied under a temporary name and gets its own once it is whole. Across file systems
  a move removes each original only after its copy is whole, and not at all if it was saved again while it was copied:
  that one stays where it was, and is listed. Cancelled, what was done stays and nothing half is left.
- **A name that is taken** stops the job with a question that shows both sides and which is newer: **Replace**,
  **Skip**, **Keep both** (`name 2.ext`), or Cancel; for two folders **Merge**. "For all the rest" answers for the
  others of the same kind: merging folders does not allow replacing files (of one file there are no others, and it is not
offered). A folder never replaces a file, nor a file a
  folder. If the file in the way was saved while the question stood open, Replace asks again, with what is there now.
  A link is never put in the place of what it leads to or into, nor of anything that its way only passes: another
  link that leads on elsewhere or nowhere (a drive that is not mounted), a file that its text names as if it were a
  folder ("“x” is a link to what it would replace", "leads into", "leads through"). That would be gone, and the link would lead to itself. This
  is judged by what the system reads through both and by every name the link's way comes by, so it also refuses a link
  over another link to the same thing; remove what is in the way first if that is what you want.

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/conflict-dark.png"><img alt="The question for a name that is taken: what is already there and what is coming, with sizes and dates and which is newer; Cancel, Keep both, Skip, Replace" src="docs/screenshots/conflict-light.png"></picture>
- **Two things of one name in one job** (from two folders of a search, two trashed versions of a file, names that differ
  only in their capitals on FAT) are both kept, the second as `name 2.ext`, and nothing is asked: an answer "for all the
  rest" was about what was there before. So it is when one of the things chosen is already in the folder the others go
  to: a job never replaces something it was itself given. The status row says how many were "kept under another name".
- **An error** (no permission, a full disk) asks for Retry, Skip or Cancel (Enter is Skip where trying again can only fail again), and names what failed: the thing itself,
  or the folder it was to go into ("“backup” can't be written to: read-only file system"). What was left out is listed
  in the job's row until you dismiss it, under what was done: "Copied 3 of 4 items · 1 item was left out", or
  "Nothing was copied".

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/error-dark.png"><img alt="The question after an error: “Taxes 2026” can’t be written to: permission denied; Cancel, Skip, Retry" src="docs/screenshots/error-light.png"></picture>

  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/left-out-dark.png"><img alt="The job’s row afterwards: Nothing was copied, 1 item was left out, and which and why" src="docs/screenshots/left-out-light.png"></picture>
- **What is mounted in a folder** is not copied with it, and a folder with something mounted in it is not deleted.
- **Nothing is deleted that is still on its way.** While a job copies or moves something, or takes it out of the
  Trash, also paused or waiting for an answer, neither it nor what it is in or has in it is deleted or moved to the
  Trash: "Wait until “Moving 3 items” has finished". Nor is anything copied or moved that is just being deleted.
- Links are copied as links. Times and permissions are kept. Pipes, sockets and devices are left out and named.

**A question waits for a name.** A job's question, and the one before the Trash is emptied, do not come over the window
while you type a name or one is on its way (after Tab, or New folder): the name is given or left first, and the job's
row says "Waiting for an answer" meanwhile. A question that has just come takes no key for a moment, and that moment
begins again with each key. Tab goes through a question's buttons from the left: the first it reaches is the one that
gives up. Closing the window while something runs asks over whatever question is open, and "Keep working" puts that
one back as it was.

**What the status row says of a job** is what was done: "Nothing was moved to Trash: 1 left out" when the one thing
could not go there, "1 deleted for good" when you chose that for something whose volume has no Trash, "Renamed “New folder” to “2025”",
"Copied “real.txt” as “real 2.txt”", "Undone: moved “a.txt”", "Nothing was
deleted", "The Trash was not emptied". A deletion in place of the Trash that you cancel half-way says "1 deleted for
good in part".

**Undo** takes back copying, moving, linking, renaming, new folders and files, moving to the Trash, restoring,
compressing and changed permissions: the last fifty, for this window. It never deletes: what a copy made goes to the
Trash. It does **not** bring back a file that Replace overwrote (the status row says how many there were), nor take back
Delete, Empty Trash or extracting. An undo that you cancel before it did anything is still the
next one to be undone; one that you answer with Skip is given up. So to keep an undo for later (its drive is not
plugged in), answer Cancel, not Skip. A folder that went when it was merged into another is made again with the permissions
it had.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/undo-dark.png"><img alt="The status row after a rename: Renamed “notes.txt” to “lisbon.txt”, and Undo beside it" src="docs/screenshots/undo-light.png"></picture>

**Renaming.** F2 turns the name into a field with everything but the extension selected. Enter gives the name; so does Tab, which
goes on to the next item, and a click elsewhere while you type. Escape leaves it as it was. A name that is empty, has a
`/` in it or is taken is refused, with the reason under the field. One name is typed at a time in the window. A name
can be changed in its capitals alone, also where the two are one name to the file system (FAT, exFAT, a folder that
folds them): `foo.txt` becomes `Foo.txt`, one of several too.

| The name as a field | A name that is refused |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/rename-dark.png"><img alt="A row of the list whose name is a text field, with everything but the extension selected" src="docs/screenshots/rename-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/rename-refused-dark.png"><img alt="The field again, and under it in red: “cv.pdf” is taken" src="docs/screenshots/rename-refused-light.png"></picture> |

**Renaming several** (F2 with more than one selected): replace text, add text before or after, or a new name with a
number. Every old and new name is shown, and clashes are marked before anything happens. If it has to stop half-way it
says where: the items renamed by then keep their new names, and Undo takes them back. No file is left under a temporary
name, with one exception: if names that were being swapped cannot be put back either, one file stays under its
temporary name, and the status row says what it was called and what it is called now.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/rename-several-dark.png"><img alt="The sheet for renaming three items: Replace text, Add text or Number; “-” replaced with “_”, and every old and new name" src="docs/screenshots/rename-several-light.png"></picture>

**Cut, copy and paste** work with Dolphin, Nautilus, Thunar and other programs through the system clipboard. Cut items
are faint until they are moved. Paste goes into the folder shown, or into the one selected folder. What was copied here
goes from the clipboard when the window closes, unless a clipboard manager keeps it.

**Archives.** Compress… makes zip, 7z, tar, tar.gz (or .tgz), tar.zst, tar.xz or tar.bz2, by the ending of the name.
Extract here makes a folder named after the archive, unless there is a single thing in it; Extract to… unpacks straight
into a folder that you choose. An archive that is damaged or asks for a password gives nothing at all.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/compress-dark.png"><img alt="The Compress sheet: the archive’s name, and zip, 7z, tar, tar.gz, tar.zst, tar.xz or tar.bz2" src="docs/screenshots/compress-light.png"></picture>

**Properties** (Alt+Enter): type, location, size (a folder's is counted while you look), dates, a link's target, what it
opens with, a volume's space, and the owner, group and permissions. Click the permission boxes and **Apply**; of several
items only the boxes you clicked change (links among them are left out, and that is said: a link has no permissions of
its own), and a folder is changed in the order that works: rights are given from the outermost in and taken away from
the deepest out. Setuid, setgid and the sticky bit are not shown, and are kept as they
are. The name is only shown there: F2 renames.

### Drag and drop

Drag items onto a folder (in the list anywhere in its row, which is outlined), a part of the location, a place or a
bookmark in the sidebar, a tab, or an empty spot of a view; from and to other programs too. Held over a folder or a
tab for a moment, it opens.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/drag-dark.png"><img alt="A picture dragged onto a bookmark, which is outlined; the status row says: Moving “tram-28.jpg” to “Projects”" src="docs/screenshots/drag-light.png"></picture>

- On the same file system it is a **move**, across file systems a **copy**. Ctrl copies, Shift moves, both make a link.
  The status row says what would happen.
- sway tells a program which keys are held only if its window has the keyboard. In another window than the one you
  dragged from, a drop that would be a move asks in a small menu: Move here, Copy here, Link here, Cancel. From programs
  that cannot be asked that way it is a copy, and the status row says so.
- A drop takes no more from where it came from than was said while you held it. One from another program that is let
  go in the very instant the pointer reached a place with another answer is not taken: "Nothing was dropped: let go a
  moment later".
- Onto the Trash it trashes; onto the **Bookmarks** heading a folder becomes a bookmark. Out of the Trash's list it
  restores to the folder you drop it on.

## The Trash

Move to Trash follows the freedesktop Trash specification, in the program itself: your home's Trash, or the volume's own
for a file on another file system, so other file managers see the same Trash. Where a volume has none, you are asked
whether to delete instead.

The Trash in the sidebar lists all of them, the last deleted first, with where each thing was. **Restore** puts it back
there, and asks if the name is taken by now; a folder that it was in and that is gone is made again, for you alone
(mode 0700). **Delete** and **Empty Trash** (over the list, and in the menu of the Trash
in the sidebar) are for good; Empty Trash deletes exactly what was counted when it asked.
While anything is being restored or copied out of a Trash, in any window of the program, neither deletes anything
("Wait until “Restoring 3 items” has finished"); and while one of them deletes, nothing is taken out and nothing else is
deleted there. Each of them, and Undo of a trashing, acts on the very thing that was listed: if that
is gone by then (emptied, or restored by another program) it says "it is no longer in the Trash", and leaves alone
whatever has got its name there since. Things whose record is lost cannot be restored: the strip counts them, and Empty Trash
deletes them too.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/trash-dark.png"><img alt="The Trash: Restore and Empty Trash… over a list with where each thing was and when it was deleted" src="docs/screenshots/trash-light.png"></picture>

| Empty Trash… | Delete… (Shift+Delete) |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/empty-trash-dark.png"><img alt="Delete 3 items in the Trash for good? This cannot be undone. Cancel, and Empty Trash in red" src="docs/screenshots/empty-trash-light.png"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/delete-dark.png"><img alt="Delete 3 items for good? This cannot be undone. Cancel, and Delete in red" src="docs/screenshots/delete-light.png"></picture> |

What is in the Trash's list is not opened or changed where it is: restore it, or copy it out. **Copy to…** and
**Copy to the other pane** copy the very item that is listed, and leave out one that was restored or deleted meanwhile
("it is no longer in the Trash"); Copy (Ctrl+C) puts paths on the clipboard as anywhere, and whoever pastes them
copies what has the name by then. A trashed folder can be
looked into, and the files in it do open with their applications, which can change them there: nothing else changes
what is in the Trash. A folder and something thrown away out of it earlier go back together in the order that works.

## Search and Recent

**Search** (Ctrl+F) looks for names under the folder shown and lists them as they are found, the nearest first; when it
ends they are put in order. **Contents**, beside the field, adds the files that have the text in them (it needs `rg`). Hidden files
are looked at only while they are shown. It stops at 10 000. Escape goes back to the folder. From Recent and the Trash it
searches Home. The Location column says where each thing is from the folder searched (that folder itself by its name); a
path too long for the column is cut at its start. Recent and the Trash say the whole path, from `~` on. Folders and
files that could not be read are counted in the status row ("2 folders and 1 file could not be read"), by a search
for names as by one for contents, and under "No names or files contain …" when nothing was found. A new search is
refused while sixteen earlier ones have not ended, which happens only where what they look through does not answer.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/search-dark.png"><img alt="A search for “bacalhau” in Home with Contents ticked: three files, and the Location column" src="docs/screenshots/search-light.png"></picture>

**Recent** has the last 200 files that your programs say they used (`recently-used.xbel`), the last used first. It is only
read: opening a file here does not add it, the application does.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/recent-dark.png"><img alt="Recent: the files last used, with where each is and when it was used" src="docs/screenshots/recent-light.png"></picture>

## Devices

The system's own disk is first, and has no ⏏. Then come the volumes that UDisks2 knows, removable ones first, also the computer's own
that the system does not use, and what else is mounted. The line under a name is the space used. A click on a volume
that is not mounted mounts and shows it; a locked one asks for its password. ⏏ unmounts it, and lets go of the drive if
that can be ejected: only when the status row says "is safe to remove" is it. A part of a btrfs volume that is mounted
through another device is not ejected by itself: the status row says which volume to eject first. Without UDisks2 only
what is mounted is listed; if it is there and does not answer, the devices stay as they were and are looked at again
three times, three seconds apart, and then at the next change.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/devices-dark.png"><img alt="The devices in the sidebar: System, Backup and CAMERA, each with a line for the space used" src="docs/screenshots/devices-light.png"></picture>

(The picture is of a session without UDisks2, so no volume has its ⏏.)

## Settings

Ctrl+, : what a new window shows, one click or two to open, folders first, hidden files, the view and icon size of
folders, whether each folder remembers its own, thumbnails and their size limit, asking before trashing and before
emptying the Trash, and the terminal's command. With none set the terminal is `$TERMINAL`, else the first installed of
`xdg-terminal-exec`, ghostty, alacritty, foot and kitty.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-dark.png"><img alt="The Settings sheet" src="docs/screenshots/settings-light.png"></picture>

## What it reads and writes

| Where | What |
|---|---|
| `~/.config/file-explorer/settings` | The settings. Lines it does not know, and comments, stay |
| `~/.local/state/file-explorer/window` | The sidebar, the preview pane, the columns, the open folders |
| `~/.local/state/file-explorer/views` | How each folder was looked at, if that is remembered |
| `~/.config/gtk-3.0/bookmarks` | GTK's bookmarks, written when you change one |
| `~/.cache/thumbnails/` | The shared thumbnails |
| `~/.local/share/Trash/`; `.Trash/<uid>` or `.Trash-<uid>` at the top of other volumes | The Trash |
| `~/.config/mimeapps.list` | By `gio mime`, when you change what a type opens with |
| `~/.local/share/recently-used.xbel`, `~/.config/user-dirs.dirs`, `mime/` and `thumbnailers/` in the data folders | Only read |
| `$XDG_RUNTIME_DIR/file-explorer.lock`, `file-explorer.sock` | One window, and the paths of later launches |

A file being copied is `.<name>.<random>.part` in its destination until it is whole; if the program is killed, that file
stays and can be deleted. Not so a `.<name>.<random>.renaming`: that is a thing itself, caught between its old name and
its new one (see Limits), and is to be renamed back.

## Its place in the desktop

| For | It uses |
|---|---|
| Opening files | `gio mime` and `gio launch`; the portal's OpenURI for Other… |
| Copy to…, Move to…, Extract to… | The portal's folder chooser, which is [rustop-dialog](../dialog/README.md)'s after its portal steps |
| E-mail…, Print… | The portal's Email and Print |
| Holding off sleep, notifications | The portal's Inhibit and Notification |
| Files for sandboxed (Flatpak) programs | The portal's FileTransfer, in drags |
| Volumes | UDisks2 on the system bus |
| Archives, contents, thumbnails | `bsdtar`, `rg` (optional), the installed thumbnailers |
| Names in other scripts | fontconfig's `fc-match`, asked once for the fonts and their order |

It needs none of them to start; what is missing is said when you ask for it. It owns `org.freedesktop.FileManager1`, by which
browsers and others show a file in its folder, and installs a service file so that D-Bus starts it for that.

`make install` also makes it the program for folders in the Rustop session, with
`inode/directory=me.olenik.file-explorer.desktop` in `~/.config/rustop-mimeapps.list`. If that file is there already it
is left alone, and the line to add is printed; an install into another `PREFIX` than `~/.local` writes nothing there
and prints the line too. The launcher entry itself names no type: with one, every other session would take Files for
folders from the install on.

## What is yours to do

- **Install it**: `make install` at the repository's root, then log in again. Not `make install-file-explorer` alone:
  this work also repaired the library that the other programs share, and each has the repair only once it is built and
  started anew (see the table under **Other programs**). Logging in again also has the session bus read the new
  service file, and sway its config, for the key.
- **To give it up again.** Do not only delete the program: the service file would go on hiding the one of Nautilus or
  Dolphin, and "Show in folder" would do nothing in any session. For "Show in folder" alone, delete
  `~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service` and have the bus read its configuration again:
  `busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig`, or log in again.
  To remove everything, do that, and also `cargo uninstall --root ~/.local file-explorer`, delete
  `~/.local/share/applications/me.olenik.file-explorer.desktop`, and take the `inode/directory` line out of
  `~/.config/rustop-mimeapps.list`. The key in `wm/sway/config` then starts nothing.
- **In other sessions** (KDE, plain sway) folders keep opening in their file manager. To change that everywhere:
  `xdg-mime default me.olenik.file-explorer.desktop inode/directory`. "Show in folder" goes to Files in every session
  from the install on, unless another file manager is running and has the name.

Everything here was tried on an off-screen sway, never on the live desktop. **Still to be tried there**:

- the real portals: the dialog for Other…, choosing a folder, e-mail, print, the notification, and whether holding off
  sleep works under sway;
- "Show in folder" from a browser while Files is not running, so that D-Bus starts it;
- Super+Shift+F;
- mounting, unlocking and ejecting real volumes, with polkit's question;
- the clipboard, and drag and drop, with Dolphin, Nautilus, Firefox and other programs, Flatpaks among them;
- FAT, exFAT and network volumes, and a mount that hangs;
- opening files with real applications, the terminal, and changing a type's default application: none was ever started;
- `make install` itself, and a folder opening in Files after it;
- Dolphin or Nautilus reading a Trash that Files wrote, and the other way round;
- a scaled screen, a touchpad, a mouse's side buttons, a keyboard layout without Latin letters.

**Other programs**, for whoever works on them next. What this work changed in the shared library (`rustop-common`), and
which programs have it once they are installed and started anew:

| Changed | Programs | What is different |
|---|---|---|
| `write_atomic` | dialog, fantical, file-preview, statusbar, system-settings, themed, weather, woodhouse | The same result. The temporary name has a counter, so two writes at once no longer fail |
| `icons::load`, `is_svg` | statusbar (icons and tray), volume-panel, woodhouse, notifications, dialog's pictures | A file of at most 64 MiB, a PNG of at most 64 megapixels; an SVG follows no `href` and is not unpacked if it is gzip; `.SVG` is an SVG too |
| `app_dirs`, `icon_roots` | statusbar, volume-panel, notifications, dialog, woodhouse | Every folder of `XDG_DATA_DIRS` is looked in, and `/usr/share` always |
| `places::NETWORK` | The file picker, so every file dialog | smb3, rclone, davfs, 9p and ceph mounts are listed as devices |
| `portal::choose_folder` | file-preview | It ends when the portal goes away, and each call has 25 seconds |

- **The notification daemon** reads a notification's icon through the shared loader now. Its own copy had no limit of
  size, read what is no plain file (a program that named a pipe as its icon held the thread for ever) and followed the
  links inside an SVG. Its PNG icons are scaled with the bilinear filter of every program's icons, where its own copy
  used bicubic.
- **The launcher** (woodhouse) lost its own check of an icon (at most 4096 px a side, a file of at most 4 MiB): the
  shared loader's limits hold there now, and a PNG is refused by what its header claims before anything is set aside
  for it. A gzip file that is *named* `.svg` was unpacked and is no icon any more (one named `.svgz` never was one).
- file-preview lists and sizes `LOGO.SVG` as the SVG it is.
- **Not changed: file-preview and the shared file picker** (rustop-dialog's, `dialog::picture` in `rustop-common`)
  still draw an SVG that the user merely looks at inside their own process, without a limit of time. Only Files
  draws one in a child that is ended after ten seconds. A hostile SVG shown in either holds its worker for as long as
  it takes.

## Limits

Left out on purpose:

- No servers of its own (`sftp://`, `smb://`, `mtp://`). What is mounted, by the kernel, sshfs or gvfs, is browsed as the
  folder it is.
- No index, tags, ratings or saved searches; no terminal in the window; no looking into archives; no plugins, version
  control marks or cloud status; no editor for the toolbar, the keys or the menus; no folders that unfold in the list, no
  compact or gallery view; no working as root, no ACLs, no checksums; no menu bar.

Known, and small enough to live with (most are a `shortcut:` comment in the code):

*Files and operations*

- Extended attributes and ACLs are not copied, and holes in a file are filled where the file system cannot share blocks.
  A copy belongs to you, and is setuid or setgid only if the original was yours.
- Permissions that are changed on a folder while it is still being copied are replaced by the original's when its copy
  ends.
- A file that is saved again in the instant between the last look at it and its removal, in a move to another file
  system, is still lost: nothing removes a file only if it is unchanged.
- A copy goes as deep as a path of 4096 bytes reaches, and says where it stopped. Deleting goes 20 000 folders deep, and
  needs one open file for each on the way down: deeper, or past the limit of open files, it says so and deletes nothing.
- A power cut in the moment after a move to another file system can lose the new name of the last file.
- Where a file system cannot rename without replacing (NFS, some FUSE), a file that another program puts there in
  that same moment can be lost.
- A merge or copy goes by path: a folder that is swapped for another, or for a link, while a question stands open has
  the other's things copied or moved. A file saved in the instant between Replace's last look at it and the replacing
  is still overwritten.
- A folder of links that lead to each other in a circle (`w` to `x`, `x` to `w`), merged over a folder that has a file
  `w`, replaces that file if you answer Replace, and the two links then lead to each other there as they did where they
  came from: each is judged as it is put, against what is there then, and the second comes where nothing was.
- In Quick Look, too, the next item waits until a hostile SVG is given up.
- A hostile SVG costs its ten seconds (of processor time: up to twenty on a busy machine) once, and the thumbnails behind it wait that long; it is then remembered as one
  without a thumbnail. What a busy machine did not get done in time is not remembered so, and is tried again the next
  time the window is opened; nor is a file whose thumbnailer never ends. An installed thumbnailer is never asked for an SVG, nor for a packed one (`.svgz`): an SVG is
  drawn here or not at all. So a packed one has its type's icon (unpacked, it could be of any size), and so has one
  that is SVG by what is in it but not by its name (`.svg`, in whatever capitals).
- A name changed only in its capitals, where both are one name (FAT, exFAT, a folder that folds them), goes by way of a
  hidden name beside it, `.<name>.<random>.renaming`. If the program is killed in that instant, or both renames fail
  (the window then says where it is), **that hidden file or folder is the original**, not a leftover: show hidden
  files and rename it back.
- On a folder that takes capitals and small letters for one name, a rename of several that swaps two names and
  changes their capitals at once (`a` to `B`, `b` to `A`) is refused with "“B” is taken": the order of a swap is
  worked out by the names as they are written.
- What the program was writing when it was killed stays under its temporary name (`.<name>.<random>.part` beside a copy,
  the like beside a settings file) and is never cleared; it can be deleted. A thumbnailer's file is cleared after an hour.
- A trashed thing is known by its record: when that was written, and what it says. It is looked at again right before
  the thing is put back or deleted, also after a question or a pause; between that look and the system's own call, which
  goes by the thing's name in the Trash, another program can still put something else under the name. That is an
  instant, and nothing closes it. Two records are taken for one only if something was thrown away twice from one path
  within one second, on a file system that keeps times no finer than that (FAT keeps them to two seconds).
- After a power cut during or right after a move to the Trash, an item's record may be empty: nothing is synced to the
  disk when trashing, as in GLib and KDE. Such an item is counted under the Trash's list ("1 more item can't be
  restored") but cannot be restored from the window. It lies in `~/.local/share/Trash/files` (or the volume's
  `.Trash-<uid>/files`), which can be opened by typing its path and copied from; Empty Trash deletes it.
- Two things of one name in a job are told by the place the first was put at, in small letters: where capitals do make
  another name, a file that only differs in them from one the job brought gets a second name without a question too.
- A name that is not valid text can be used like any other, but editing it, or copying its path, makes the unreadable
  letters `�`.
- A folder whose copy is cancelled is left open to you alone (mode 0700), with what was copied into it.
- After a folder is moved to the Trash its size is added up, for other programs; on a huge one Pause and Cancel wait for that.
- What is deleted is not held back for a job that puts things **into** it: delete a folder that something is being moved
  into, and what has arrived there goes with it; the rest stays where it was. Nor for what another program takes: a
  drag out of the Trash into one, or another window's copy of something outside the Trash. Two jobs at one thing (two
  restores of one item, a copy and a restore) lose nothing, but what they take can end up in two places.
- A job that hangs on a dead mount never ends, also when it is cancelled, and until then what it copies can't be deleted,
  nor the Trash emptied if it takes something out of one. Closing the window ends it.
- Something renamed or moved within its file system while a job still copies it is not known for the same thing by its
  new path, and can be deleted under the job.
- "The same thing" is told by its path there: reached by a link or a second mount, it is not known for it.
- An undo that is cancelled part-way cannot be gone on with, except one of a rename.
- New folder with selection is two operations, and is undone in two: the first Undo puts the items back where they
  were, the second takes the folder away.
- Which file of an archive is being unpacked or packed is not shown, only how fast it goes.
- Several archives are unpacked all at once, and about 30 000 items are the most that can be compressed together.
- The Trash of a btrfs subvolume that is not mounted by itself is not found: you are asked about deleting. A folder of the
  Trash that you reach through a link is not known to be the Trash's. A drag out of another window's Trash is refused.
  Dragged out of the Trash into a program that takes more than ten seconds to move it away, a thing leaves its record
  behind: it is counted as one that can't be restored until Empty Trash.
- Before Linux 5.8 a folder mounted a second time is not noticed.

*What the window knows*

- A folder whose parent is renamed is not told, nor one that is deleted while a program holds it open, nor
  a change in the instant between reading a folder and beginning to watch it; F5 reads it again. Other volumes' trashes are looked at when the window
  gets the focus or a job ends.
- In a search's results, a thing renamed together with the folder it is in is missing until F5. Nothing new is added to
  results.
- The rubber band in the icon view, made smaller again, keeps items that have scrolled away.
- Special folder icons go by the English names (`Downloads`).
- On a mount that hangs (see "A folder that does not answer"), Recent says that it does not answer too if a file on
  it was used. Some things share a thread with what waits there, and wait as long: the item counts of other folders,
  the next items in Quick Look until it is opened again, the Trash's count and Empty Trash if a volume's Trash is
  there, the bookmarks and templates, and what search results and Recent hear of later jobs. Sixteen such folders
  asked for at once keep the next from being read ("Too many folders do not answer"), and each time a dead folder is
  asked again one more of the sixteen is taken until one answers: six for one folder at the most. With sixteen files on dead mounts being opened, a seventeenth is said not to answer though it only
  waits.
- What is dropped on Bookmarks from a folder that does not answer is not bookmarked, and nothing says so.
- Keys typed for a name are dropped (see "Typing ahead for a name") also where you had seen what happened: within a
  second after a name was refused, its field went away or Tab found nothing next. After a click, what is typed waits
  for up to five seconds while a job that gives or makes a name still runs. The line about dropped keys can be replaced
  a moment later by what the job itself has to say.
- Three things that must fall into one and the same frame: a press into a name's field just as a new listing moves its
  row leaves the field, as a press beside it does; F5 in the field of an item that goes from the listing just then counts
  as leaving the field, and what you type on is the list's; and a click into a field that is just opening overtakes the
  letters that wait for it: they then go in where you clicked, and not in place of the name.
- Keys that come before a folder just opened is listed choose nothing in it. Text pasted into a name's field comes when
  the clipboard's owner hands it over: behind what was typed meanwhile, and not at all if Enter or Tab ended the field
  first.
- An emoji that only a colour font has (🎉) is a box. The first time in a session, names in other scripts are boxes
  for the moment until fontconfig has answered.
- In a name's field in a column beside the focused one, the first click only gives it the keyboard.

*Other programs*

- An application whose entry is in a folder below `applications`
  (Wine's) is not offered. The terminal's command is split at spaces, without quotes.
- A portal that was restarted no longer knows the program's name.
- Thumbnailers run as they are installed, without a sandbox, as KDE's do: one is trusted with the files it is given.
- `bsdtar`, `rg` and a thumbnailer are ended with the program, also when that is killed; a program that `bsdtar` starts
  itself for a rare kind of compression is not.
- Paste into a Flatpak program that cannot see the folder does not work; a drag does. A program that never hands over
  what it copied keeps one thread until it ends.
- Properties asked of tens of thousands of files goes on looking for their application after it is closed, and a menu
  opened on as many goes on looking at their types.
- Only the first seat's pointer can drag.
- A folder can be shown twice if the window that was open stood still for more than four seconds just as another launch
  handed it over: that launch then shows it in a window of its own, and the first shows it too once it goes on.
- If another file manager was running when this one started, "Show in folder" stays that one's, and works again only once
  this window is opened anew.
- In Quick Look, rows of rare wide letters may be cut off. The frame it shows of a small video is blurred: the
  desktop's thumbnailer enlarges it to the size asked for, and the video's own size is not known here.

## Size and speed

Measured on this machine, off screen: see the section "Task 20: Sizes, speed, memory, the manual" of
[the ledger](docs/superpowers/plans/2026-12-31-file-explorer-ledger.md). Bounds: 96 MiB of thumbnails, 100 places of history a
tab, 50 undos, 50 closed tabs, 10 000 found files. Idle it uses no CPU.

## Working on it

```sh
cargo test -p file-explorer
cargo test --release -p file-explorer huge -- --ignored --nocapture   # what a folder of 200 000 costs
```

Windows are only opened off screen. Begin **every** shell call with the first line: it points the shell at a sway, a home
folder and a bus address of the checkout's own, and ends the shell if any of them would be the live session's.

```sh
. /path/to/rustop/file-explorer/dev/offscreen.sh
target/release/file-explorer ~ >/dev/null 2>&1 &
file-explorer/dev/scheme solarized-light               # switches the colours, with a themed of its own there
grim /tmp/shot.png
```

`offscreen.sh` sets `FILE_EXPLORER_MOUNTS=/dev/null`. The program reads its table of mounts from the file that this
names, in place of `/proc/self/mountinfo`; with an empty one it knows no volume's Trash but that of the off-screen
home, so Empty Trash cannot reach a real one. The devices in the sidebar are still the computer's own: do not click them.

`dev/screenshots.sh` takes this manual's pictures again, all of them or those named (`file-explorer/dev/screenshots.sh tabs
trash`), in a made-up home that it binds over the real one in a mount namespace of the program's own. Its positions are
those of the window as it is laid out now: after a change to the layout, look at what it took.

`examples/drive.rs` is a pointer and a keyboard for that sway (`cargo build --release -p file-explorer --example drive`;
the operations are listed at its top). `statusbar/scripts/headless` has `click` and `wheel`, and `bus` for a test bus, on
which a stand-in answers for the portal.

The design, the plan and the ledger of every decision are in [docs/superpowers/](docs/superpowers/).
