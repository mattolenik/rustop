# The focused app's menu in the bar

For the swayfx fork (`~/widgets/swayfx`, a branch off `fork`) and rustop (`statusbar`,
`rustop-common`). A project: the fork's part first, then the bar's.

## Intent

Matt wants the traditional menu of an app (File, Edit, View…) shown in the bar for the window
that has the focus, as macOS does, instead of inside each window.

This version does it for **Qt 6 apps and Chromium on Wayland** and for **X11 apps** that announce
their menu the old way. **Electron apps keep their own menubar** until Electron can say which
window a menu belongs to (see "Electron"). GTK is a later project of its own (see "Not in it").

## What the spike showed (2026-12-29, off-screen sway and a virtual KWin, private bus)

The throwaway code is in the worktree `.worktrees/appmenu-spike` (branch `spike/appmenu`,
uncommitted): `statusbar/src/appmenu.rs`, and in `statusbar/spike/` the fixtures and the scripts.
Nothing of it is kept as it is.

**Qt 6 on Wayland**

- A Qt app looks once, when it starts, for the name `com.canonical.AppMenu.Registrar` on the
  session bus. If it is owned, the app hides its own menubar and exports it on its own bus
  connection as `com.canonical.dbusmenu`, one object per window that has a menubar
  (`/MenuBar/<n>`). It makes no call to the registrar. Seen with KWrite, Dolphin, Konsole, Okular,
  Qt Assistant, Linguist and Designer, with and without `QT_QPA_PLATFORMTHEME=kde`.
- An app started before the name was owned keeps its own menubar. An app started under it has no
  menubar of its own until it exits, also while nobody owns the name.
- The bar's tray code already reads and draws such menus; clicks sent back as `Event(id,
  "clicked")` act in the app, and checkmarks read back right.
- Which menu belongs to which window, Qt tells only the compositor, with the Wayland protocol
  `org_kde_kwin_appmenu` (it binds version 1). Logged under KWin with a fixture of one process and
  five windows:
  - on the window's `wl_surface`, **before** it becomes an xdg toplevel:
    `manager.create(appmenu, surface)`, `appmenu.set_address(":1.11", "/MenuBar/1")`;
  - at once after: `appmenu.release()`, a new `create` on the same surface and
    `set_address(":1.11", "/MenuBar/2")`. The first address is dead, the second is the menu;
  - a dialog and a window without a menubar send nothing.
- Matching by process id instead (no change to sway) shows the first window's menu for every
  window of the process, and a click from the bar acts in that first window: with the fixture's
  window B focused, the log read `A: Alpha > Say A`. Counting windows against menubars fails too,
  since windows without a menubar are in between.
- Idle, with a menu shown, the bar used no CPU.

**Chromium on Wayland** does as Qt does once the compositor has the protocol: under KWin it sent
`set_address(":1.5", "/com/canonical/menu/1")` for its window, and that menu read File, Edit,
View, History, Tools, Profiles, Help. It has no menubar of its own to lose. On today's sway,
without the protocol, it does nothing.

**Electron on Wayland** (a fixture of two windows, `electron43`):

- On today's sway, registrar or not: both windows keep their menubar, nothing is announced.
- Under KWin with a registrar: both windows report their menubar hidden, nothing is sent over
  Wayland, and each window calls the registrar, `RegisterWindow(1, "/com/canonical/menu/1")` and
  `RegisterWindow(2, "/com/canonical/menu/2")`. The numbers count the process's windows and mean
  nothing to sway. Both menus read the same (the app's one menu).
- A click on the same entry of either menu acted in the window that had the focus (B both times),
  not in the window the menu was registered for. Electron 43's source says the same
  (`lib/browser/api/menu.ts`: the handler gets `BaseWindow.getFocusedWindow()`), and that focused
  means holding the keyboard, with no memory of the last window: without one, Close, Copy, Paste,
  Reload and the like do nothing.
- With `ELECTRON_FORCE_WINDOW_MENU_BAR=1` in its environment (Electron's documented switch) the
  fixture kept both menubars and registered nothing, protocol and registrar present.

**Qt on X11** (the Qt 6 fixture with `QT_QPA_PLATFORM=xcb`, a sway with XWayland): each window
with a menubar calls `RegisterWindow(<X11 window id>, "/MenuBar/<n>")`, with the same first-dead
then-real pair (`register /1`, `unregister`, `register /2`). The id is the `window` of that view
in sway's tree. When the registrar's owner was replaced, **nothing registered again**.

## Goals

- With a Qt 6 or Chromium window focused, the bar shows that window's own top-level menus. A
  click opens one, a click on an entry acts in that window.
- What the menu shows is current: entries greyed out, checked, renamed, added or removed by the
  app are so in the bar the next time it is looked at, without polling.
- The bar costs nothing while idle, and a slow or hung app never stalls it.
- Hiding the item gives apps their own menubar back (those started afterwards).
- No app is left without a menu because of this: X11 apps that hide their menubar get it in the
  bar, also after the bar restarts, and Electron apps keep theirs in the window.

## Anti-goals

- A click that acts in another window than the focused one. Better no menu than the wrong one.
- An app left with no menu at all for longer than a restart of the bar takes.

## What changes in swayfx

1. **The protocol.** `protocols/appmenu.xml`, copied from KDE's plasma-wayland-protocols with its
   licence header, added to `protocols/meson.build`. The global
   `org_kde_kwin_appmenu_manager`, version 1, for every client.
2. **The address is kept per surface.** `create` ties an appmenu object to a `wl_surface`;
   `set_address` stores the service name and the object path for that surface. It has to be the
   surface: the toplevel, and so the view, does not exist yet when Qt sends it. When several
   objects were made for one surface, the address set last is the surface's. It stays until a
   new one is set, an empty one is set, or the surface goes away. Releasing an object changes
   nothing, as in KWin: when a window's menubar is replaced Qt names the new menu and releases
   that same object at once (found while building this, 2026-12-29; the first draft forgot the
   address then). The bar takes a menu that no longer answers as no menu.
3. **IPC.** A view's node in `get_tree`, and in window events, has
   `"appmenu": {"service": ":1.11", "path": "/MenuBar/2"}`, or `null` without one. For xdg and
   xwayland views alike; an xwayland view never has one.
4. **An event.** When the address of a mapped view's surface changes or is forgotten, sway sends
   the window event with `"change": "appmenu"`. This is what makes the bar follow an app that
   swaps its menubar (Qt Designer does while it starts).
5. `docs/appmenu.md`, and `test/appmenu.sh` in the way of the other tests there, run with the Qt
   fixture: A and B have different addresses, the dialog and the plain window `null`, the late
   window gets one, and the event arrives.

Nothing is drawn and no command is added. A client may name any service; the bar then only reads
a menu from it and clicks what the user clicks.

The global by itself changes two kinds of apps, bar or no bar: Chromium starts to export a menu
(harmless), and Electron starts to ask for a registrar. Electron hides its menubar only when a
registrar is on the bus too, which is the bar's doing, and not at all with the session's variable
(see "Electron").

## What changes in rustop

### `rustop-common`

A new bar item, `Item::Menu`: id `menu`, name "App menu", on the left after `Title` by default
(`ALL`, its length, `LEFT`). system-settings lists it by itself.

### `statusbar`

**From sway.** `SwayState` gets, for the focused view: its menu address (`appmenu`), its shell
and its X11 window id (`window`), read in `sway/tree.rs` by pure functions with tests. The
bar already takes a new snapshot on every window event, so the new `appmenu` change needs nothing
more. While the bar itself holds the keyboard (one of its menus is open, or it is rearranging)
sway reports no focused window: the bar keeps the last window's menu for that time, or a snapshot
would take the menu away under the pointer.

**A worker, `appmenu.rs`,** shaped like `tray.rs` (a thread, tokio, zbus, commands in, `Update`
out), replacing the spike's:

- *The name.* It owns `com.canonical.AppMenu.Registrar` exactly while the item is shown in the
  layout and the compositor offers `org_kde_kwin_appmenu_manager` (the second part added
  2026-12-30, see "Order of going live"), and asks for it queued, so that of two bars on one bus (the live one and the VNC
  desktop's) the second takes over when the first goes.
- *The registrar.* It serves the interface at `/com/canonical/AppMenu/Registrar`:
  `RegisterWindow(u windowId, o menuObjectPath)` keeps, per caller, id → path together with the
  caller's bus name; `UnregisterWindow(u)` drops the caller's entry for that id;
  `GetMenuForWindow(u) → (s, o)` answers from the table. A caller that leaves the bus is dropped.
- *The table outlives the bar.* Apps register once, so it is written to a file in the runtime
  folder at every change and read at start, without the entries whose bus name is gone.
- *Which menu,* for the focused window, the first that applies:
  1. sway's `appmenu` address (Qt 6, Chromium);
  2. an xwayland window: the entry registered for its X11 id;
  3. none. Never by process id.
- *Reading.* `GetLayout` of the whole menu, turned into rows by the tray's code (moved where both
  use it). While a menu is the current one, the worker listens to that object's `LayoutUpdated`
  and `ItemsPropertiesUpdated` and reads again, coalesced. A menu being opened gets `AboutToShow`
  for itself and its submenus first, then one more read (apps fill menus late: Dolphin's "Create
  New", all of Electron's).
- *Clicking.* `Event(id, "clicked", …)` to the menu the row came from, **sent once the window has
  the keyboard again**: the bar closes the menu, gives the keyboard back, waits until sway reports
  that window focused (at most 0.5 s), then sends. An app may act on what has the focus (Paste),
  and some do nothing without it; KDE's menu had that bug with VS Code (bug 490590) and stopped
  taking the focus. The Qt entries tried in the spike worked without this, but none of them
  depended on the focus.
- *Limits.* Every call has a timeout (1 s); a failed or late answer means no menu for that
  window until the next focus or `appmenu` event. One request in flight per kind, the latest
  wins.

**The item.** One clickable title per top-level menu, mnemonics stripped, in `subtle`. It shows
when the focused window has a menu, and while rearranging by its name, as `Title` does. Titles
that do not fit the room left are left out whole.

**The menu.** The tray's menu surface and `ui::menu`, with three additions for app menus only:

- A submenu is a row that opens and closes in place on a click (closed at first), its rows one
  level deeper. App menus are too deep to show flat: Dolphin's File was 1000 px tall in the spike.
- An entry's shortcut (dbusmenu's `shortcut`) is shown at the right in `dim`, since the menubar
  this replaces showed it.
- A menu taller than the room under the bar stops at the screen's bottom and scrolls with the
  wheel. Today about 35 rows fit and the rest would be cut off, with the app's own menubar gone.

Tray menus, the bar's own menu and the system menu look and work as before.

**Docs.** The item in `statusbar/README.md` and the root `README.md`; in `statusbar/AGENTS.md`,
that a test bus must not be able to start services (the spike's bus config has no service
folders) and that a bar on the live bus would take Matt's apps' menubars. The fixtures (Qt:
PySide6; Electron: `electron43`) move to `statusbar/scripts/`. `scripts/headless` learns to run a
sway other than the installed one (the fork's build, before it is installed) and to leave
XWayland on.

## Electron

**Decided: Electron is left out (Matt's yes, 2026-12-29).** Once sway has the protocol and the bar owns the name, an Electron app
on Wayland (Signal, and whatever else runs on `electron`) hides its own menubar and registers its
menu under a number sway cannot tie to a window. Nobody has solved that: it is Electron's bug
(issue 34335, open since 2022; the fix, pull request 54629, makes Electron send the address per
window as Chromium does, and is not merged). On Plasma such windows have no menu at all.

**Proposed: leave Electron out.** `wm/rustop-session` exports
`ELECTRON_FORCE_WINDOW_MENU_BAR=1`, and the config's `import-environment` line carries it to
programs systemd starts. Electron apps then keep their menubar in the window, as today. When
Electron's fix is released its apps send the address and come in by rule 1 with no change to the
bar; the variable goes then. Until then the bar has no rule for them and shows no menu.

The other way, **taking them in by pid**, is what two small projects do (below). It would show
the menu, and by the measurement above a click acts in the focused window whichever menu is used.
It costs a third rule, depends on the click arriving after the focus is back, breaks for an app
that gives its windows different menus, and brings two open Electron bugs with it (the menubar
stays hidden after the registrar goes, issue 56066; checkmarks go stale, 56070). Not proposed.

## What others do (researched 2026-12-29)

- **KDE Plasma:** only the per-window address, sent on to its panel; no pids. The registrar's
  numbers are used for X11 windows alone.
- **vala-panel-appmenu** (Xfce, MATE, Budgie): the address per window from the compositor (Wayfire
  over IPC, MATE by a protocol of its own); on Wayland it never asks the registrar.
- **Lomiri:** a registrar of its own that takes a surface id, falling back to one menu per pid.
- **Heaven** (Cuarzo) and **Orbit Global Menu** (GNOME): by pid, the menu registered last, or the
  first found. Orbit's manual tells users to run Electron, Chromium and Qt as X11 apps instead.
- **Chromium, Qt, Firefox:** the KDE protocol. A standard successor (`xdg-dbus-annotation`,
  wayland-protocols merge request 493) is not merged; nothing here waits for it.

Nobody ties a registrar number to a Wayland window.

## Order of going live

The fork first: I build it, Matt installs it with sudo and logs in again. Then the bar, installed
and restarted. The item needs the fork to work, but a bar installed before it does no harm: the
bar asks for the registrar's name only when the item is shown and the compositor it is connected to
offers the Wayland global `org_kde_kwin_appmenu_manager`. Under a sway without it the item shows
nothing and Qt apps keep their menubars. The bar looks once, at its start, and does not bind the
global.

Matt's saved layout does not know the item, so it goes to the end of the left side, the side it
starts on; he moves it with Rearrange, or hides it.

## Testing

- Pure, with tests: the tree functions; which-menu's three rules; rows from a layout with submenus
  open and closed; shortcut text; the registrar's table and its file.
- The fork: `test/appmenu.sh`, above.
- Off screen, on a private bus that can start nothing, with the Qt fixture: each of A, B and the
  late window shows its own menus; the dialog and the plain window show none; with B focused a
  click logs `B: …`; a check entry shows its tick after the click; with the item hidden a newly
  started fixture has its own menubars; after a restart of the bar the menus are back.
- Real apps there: Dolphin (two windows, View > Show Hidden Files differs per window), KWrite
  (a long submenu scrolls), Qt Designer (its menu appears without refocusing), Chromium with a
  scratch profile.
- The focus at a click: the Qt fixture gets an entry that logs whether its window is the active
  one when the click arrives; it must be.
- Electron there: with the session's variable the fixture's two windows keep their menubars and
  the bar shows none; the variable is in `rustop-session` and in the `import-environment` line.
- X11 there, XWayland on: the Qt fixture with `QT_QPA_PLATFORM=xcb` shows each window's own menu,
  also after a restart of the bar.
- Idle CPU of the bar with a menu shown, and memory after opening many menus.

## Approaches

1. **The protocol in the fork, the address read from sway (chosen; Matt's yes, 2026-12-29).**
   Exact per window for Qt and Chromium, also for dialogs and windows without a menu, and it
   follows a menubar that is swapped. About 150–200 lines of C, an estimate.
2. **Match by process id, no change to sway (spiked).** Right for an app with one window. With
   more, the wrong window's menu, and clicks that land in a window not looked at. Dropped, also
   for Electron (see there).
3. **A daemon of its own for the name and the menus, the bar only drawing.** Menus would outlive
   a bar crash, but the bar is back within 2 s, finds Wayland menus again through sway and the
   registered ones in its file. One more program for that is not worth it.
4. **GTK as well, now.** Needs `appmenu-gtk-module` installed, a second protocol in the fork
   (`gtk_shell1`) and a second menu format in the bar (`org.gtk.Menus`), none of it tried.
   Roughly three times this. Later, on its own.

## My calls (not asked; say if one is wrong)

1. **Pointer only.** With the menubar gone from the window, Alt+F no longer opens File, and the
   bar's menu has no keys but Escape. Opening the menu from a key, arrows and letters would be a
   next step.
2. **A dialog shows no menu.** Qt names none for it, and the app's menu would act on the window
   behind it. macOS keeps the app's menu there; here the titles go away while a dialog has the
   focus.
3. **Submenus open in place** on a click, not as fly-outs to the side: the bar has one popup
   surface.
4. **No moving along the titles with a menu open.** To get from File to Edit: close, click Edit.
   A click on another title with a menu open should at least open that one; whether the popup's
   grab allows it is for the builder to find, and to say if not.
5. **Title and menu are two items.** The window's title stays where it is; the menu comes after.
6. **The name follows the item.** Hidden item, no name, apps started from then on keep their own
   menubar. No separate switch. (Nor is there a name under a sway without the protocol.)
7. **X11 apps are in**, through the registrar, because owning the name takes their menubar.
8. **Long menus scroll** with the wheel.
9. **The registered menus are kept in a file**, so a restart of the bar does not lose them.
10. **No icons** in app menus.
11. **A click waits for the window to have the keyboard back**, up to 0.5 s, then is sent anyway.

## Not in it

- Electron apps, until Electron sends the address per window (see "Electron").
- GTK 3 and GTK 4 apps: they keep their own menus.
- Firefox: its source has the KDE protocol behind a setting, so it may come in by rule 1 once that
  is switched on. Not tried, and nothing is done for it here.
- A menu for a window that has none (no fallback entries such as Close).
- Searching the menu's entries.
- A second bar's registered apps: of two bars on one bus only the one that owns the name hears
  `RegisterWindow`.

## Left to the builder

- How sway keeps the address on a surface (a `wlr_addon`, or a list with a destroy listener) and
  where the file lives.
- The row type: `TrayEntry` grown by the shortcut and the open/closed state, or a type of its own.
- Where the open/closed state of submenus is kept, and that it is forgotten when the menu closes.
- The exact timeout, how reads are coalesced, and the table file's name and format.
