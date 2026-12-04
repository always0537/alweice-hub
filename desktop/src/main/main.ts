import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { app, BrowserWindow, ipcMain } from 'electron';
import type { CoreApi, EnsureResult, StatusJson } from '../core-api.ts';
import type { HubState } from '../hub-state.ts';
import { addToPath } from '../shell-profile.ts';
import { VERSION } from '../version.ts';
import { fakeState } from './fake.ts';
import { appBundlePath, inApplications, launcherPath, portArg } from './location.ts';
import { hubState, loadingState } from './state.ts';
import { restrictContents, webPreferences } from './window.ts';

const POLL_MS = 5000;

const port = portArg(process.argv);
let win: BrowserWindow | null = null;
let current: HubState = loadingState(port, VERSION);
let core: CoreApi | null = null;
let ensureResult: EnsureResult | null = null;
let wrongLocation = false;
let notInstalled = false;
let polling = false;
let pollAgain = false;

const report = (e: unknown) => console.error(e instanceof Error ? (e.stack ?? e.message) : String(e));

function send(state: HubState) {
  current = state;
  if (win && !win.isDestroyed()) win.webContents.send('hub:state', state);
}

async function loadCore(): Promise<CoreApi> {
  const dir = app.isPackaged ? join(process.resourcesPath, 'core', 'dist') : join(app.getAppPath(), '..', 'core', 'dist');
  const [status, ensure] = await Promise.all([
    import(pathToFileURL(join(dir, 'status.js')).href),
    import(pathToFileURL(join(dir, 'ensure.js')).href),
  ]);
  return { getStatus: status.getStatus, ensure: ensure.ensure };
}

async function poll() {
  if (polling) {
    pollAgain = true;
    return;
  }
  polling = true;
  try {
    let status: StatusJson | null = null;
    try {
      if (core) status = await core.getStatus(port);
    } catch (e) {
      report(e);
    }
    send(hubState({ port, desktopVersion: VERSION, status, ensure: ensureResult, wrongLocation, notInstalled }));
  } finally {
    polling = false;
  }
  if (pollAgain) {
    pollAgain = false;
    await poll();
  }
}

/** Registers and starts the bundled core unless something already is (packaged app only) */
async function setUp(c: CoreApi) {
  const launcher = launcherPath(process.platform, process.execPath, process.resourcesPath);
  if (!existsSync(launcher)) {
    notInstalled = true;
    return;
  }
  // The core registers this as the login item's command; it is not passed on to processes the core starts
  process.env.ALWEICE_HUB_LAUNCHER = launcher;
  if (process.platform === 'darwin' && !inApplications(appBundlePath(app.getPath('exe')), app.getPath('home'))) {
    wrongLocation = true;
    return;
  }
  try {
    ensureResult = await c.ensure({ port, mode: 'install-if-none' });
  } catch (e) {
    report(e);
  }
  if (process.platform === 'darwin') {
    try {
      await addToPath(launcher, app.getPath('home'));
    } catch (e) {
      report(e);
    }
  }
}

function createWindow() {
  win = new BrowserWindow({
    width: 640,
    height: 400,
    title: 'Alweice Hub',
    autoHideMenuBar: true,
    webPreferences: webPreferences(join(import.meta.dirname, '..', 'preload', 'preload.cjs')),
  });
  restrictContents(win.webContents);
  win.webContents.on('did-finish-load', () => send(current));
  win.on('closed', () => {
    win = null;
  });
  void win.loadFile(join(import.meta.dirname, '..', 'renderer', 'index.html'));
}

async function start() {
  createWindow();
  const fake = fakeState(app.isPackaged, process.env);
  if (fake) {
    send(fake);
    ipcMain.on('hub:refresh', () => send(fake));
    return;
  }
  // Until the core is loaded and ensure is done, the window keeps showing loading
  let ready = false;
  ipcMain.on('hub:refresh', () => (ready ? void poll() : send(current)));
  try {
    core = await loadCore();
    if (app.isPackaged) await setUp(core);
  } catch (e) {
    report(e);
  }
  ready = true;
  await poll();
  setInterval(() => void poll(), POLL_MS);
}

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', () => {
    if (!win) return;
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
  });
  // Closing the window ends the app; the core keeps running on its own
  app.on('window-all-closed', () => app.quit());
  void app.whenReady().then(start);
}
