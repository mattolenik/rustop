// Test fixture: one Electron process, two windows, one application menu. Logs which window a click reaches.
const { app, BrowserWindow, Menu } = require('electron');
const log = (...a) => console.log('FIXTURE', ...a);
app.whenReady().then(() => {
  Menu.setApplicationMenu(Menu.buildFromTemplate([
    { label: 'Fixture', submenu: [
      { label: 'Say', click: (item, win) => log('click Say: window', win ? win.getTitle() : null, '/ focused', BrowserWindow.getFocusedWindow()?.getTitle() ?? null) },
      { label: 'Check', type: 'checkbox', click: (item, win) => log('click Check:', item.checked, 'window', win ? win.getTitle() : null) },
    ] },
    { label: 'Edit', submenu: [{ role: 'copy' }, { role: 'paste' }] },
  ]));
  const mk = (t) => { const w = new BrowserWindow({ width: 400, height: 300 }); w.loadURL('data:text/html,<title>' + t + '</title>' + t); return w; };
  const wins = [mk('Electron A'), mk('Electron B')];
  setTimeout(() => { for (const w of wins) log(w.getTitle(), 'menuBarVisible', w.isMenuBarVisible()); }, 3000);
});
