const { app, BrowserWindow, dialog, Menu, nativeImage, session, shell, Tray } = require('electron');
const path = require('node:path');
const { resolveServerUrl } = require('./config');
const { checkTimeSync } = require('./time-sync');
const { createServerTray } = require('./tray');

const serverUrl = resolveServerUrl(process.env, app.getAppPath());
const serverOrigin = new URL(serverUrl).origin;
let serverTray = null;

function isServerOrigin(url) {
  try {
    return new URL(url).origin === serverOrigin;
  } catch {
    return false;
  }
}

function openExternally(url) {
  try {
    const { protocol } = new URL(url);
    if (protocol === 'http:' || protocol === 'https:') {
      shell.openExternal(url);
    }
  } catch {}
}

const STAY = 0;
const LEAVE = 1;
const UNLOAD_PROMPT = {
  type: 'warning',
  message: 'Perio readings are not saved, and leaving this page loses them.',
  buttons: ['Stay', 'Leave and lose the readings'],
  defaultId: STAY,
  cancelId: STAY,
  noLink: true,
};

function createWindow() {
  const window = new BrowserWindow({
    width: 1440,
    height: 900,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      webSecurity: true,
    },
  });

  const keepOnServerOrigin = (event, url) => {
    if (!isServerOrigin(url)) {
      event.preventDefault();
      openExternally(url);
    }
  };

  window.webContents.on('will-navigate', keepOnServerOrigin);
  window.webContents.on('will-redirect', keepOnServerOrigin);

  window.webContents.on('will-prevent-unload', (event) => {
    if (dialog.showMessageBoxSync(window, UNLOAD_PROMPT) === LEAVE) {
      event.preventDefault();
    }
  });

  window.webContents.setWindowOpenHandler(({ url }) => {
    if (isServerOrigin(url)) {
      window.loadURL(url);
    } else {
      openExternally(url);
    }
    return { action: 'deny' };
  });

  window.loadURL(serverUrl);
  return window;
}

function openMainWindow() {
  const [existing] = BrowserWindow.getAllWindows();
  if (existing) {
    if (existing.isMinimized()) {
      existing.restore();
    }
    existing.show();
    existing.focus();
    return existing;
  }
  return createWindow();
}

function destroyTray() {
  serverTray?.destroy();
  serverTray = null;
}

app.whenReady().then(() => {
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) => {
    callback(false);
  });
  session.defaultSession.setPermissionCheckHandler(() => false);

  serverTray = createServerTray({
    Tray,
    Menu,
    nativeImage,
    onOpen: openMainWindow,
    onQuit: () => app.quit(),
  });
  globalThis.__prakariTray = serverTray;
  app.prakariTrayState = () => serverTray?.getTrayState() ?? null;

  createWindow();

  checkTimeSync({ env: process.env })
    .then((result) => {
      serverTray?.setTimeSync(result);
    })
    .catch(() => {});

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) {
      createWindow();
    }
  });
});

app.on('window-all-closed', () => {
  destroyTray();
  app.quit();
});

app.on('will-quit', () => {
  destroyTray();
});
