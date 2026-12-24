# System menu, About this computer and System settings: design

Date: 2026-12-24. Status: built from Matt's request of that day; the calls marked "my call" were
not put to him first.

## What Matt asked for

- A permanent, leftmost button on the bar, like the top-left button on a Mac, with the icon ♣.
- Its menu: About this computer | System settings… | Force Quit… | Sleep, Restart…, Hibernate,
  Shut Down… | Lock Screen, Log Out $USER….
- Two new apps, kept basic: one for About this computer, showing system information that is easy
  to get from standard or installed command-line tools, and a settings application.
- Settings, for now: the theme picker (the bar's own picker stays), and a page for the bar with a
  switch for every item.
- The bar's right-click menu loses its item checklist: it keeps Rearrange and gains Settings,
  which opens that page.
- The power and log-out choices move from the power-button widget to the menu; the widget and its
  bar item are deleted.

## My calls

- **Names.** `about-computer` and `system-settings` (app ids `me.olenik.<name>`).
- **About this computer reads `fastfetch`**, which is installed and answers in about 10 ms with
  every line the window shows. No fallback without it: the window says fastfetch failed.
- **system-settings is a window of its own**, not a popup: floating and centred, not sticky, and
  without close-on-click-elsewhere. Changing what the bar shows means looking at and clicking the
  bar, which closes sticky popups. It has the popups' Detach and Close buttons (asked for by Matt
  after the first build).
- **Force Quit… opens activity-monitor**, which already ends processes (Kill and Force). Matt
  asked for two new apps, not three.
- **Restart…, Shut Down… and Log Out… need a second click** in the menu ("Click again to
  restart"); Sleep, Hibernate and Lock Screen act at once. That is the difference the ellipses
  mark on a Mac, without a dialog. The power-button widget asked for nothing.
- **♣ is not a layout item.** It is not in `layout.json`, has no switch, does not jiggle and
  works while rearranging.
- **The theme picker is shared, not copied**: theme-panel is now a library too (`ui::Picker`), and
  system-settings shows that as its Themes page. On the page Enter and Escape close nothing, so
  there is no putting back the previous picks.
- **The bar's layout model moved to `rustop-common`** (feature `bar`) so the settings app reads
  and writes the same file with the same code. The bar now watches the file and takes up a change
  at once, in place of reading it when its menu opens.
- **The power commands moved to `rustop-common::power`**, used by the bar and woodhouse.
- An old `layout.json` that names `power` still loads: unknown ids are ignored.

## Not done

- No screenshots of the two apps in the README.
- No pages in system-settings beyond Themes and Status bar.
- No key binding for either app.
