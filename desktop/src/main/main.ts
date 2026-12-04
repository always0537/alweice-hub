import { appendFileSync, existsSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { app, BrowserWindow, dialog, ipcMain } from 'electron';
import type { CoreApi, EnsureResult, StatusJson } from '../core-api.ts';
import type { HubState } from '../hub-state.ts';
import { addToPath } from '../shell-profile.ts';
import { VERSION } from '../version.ts';
import { BACKGROUND_ENV, BACKGROUND_FLAG, fallbackLogFile, logLine, reentered, startInBackground } from './background.ts';
import { fakeState } from './fake.ts';
import { appBundlePath, inApplications, launcherPath, portArg } from './location.ts';
import { hubState, loadingState } from './state.ts';
import { restrictContents, webPreferences } from './window.ts';

const POLL_MS = 5000;

let port = 7800;
let portError: string | null = null;
try {
  port = portArg(process.argv);
} catch (e) {
  portError = (e as Error).message;
}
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
  const [status, ensure, config] = await Promise.all(
    ['status.js', 'ensure.js', 'config.js'].map((f) => import(pathToFileURL(join(dir, f)).href)),
  );
  return { getStatus: status.getStatus, ensure: ensure.ensure, logFile: config.logFile };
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

/** The Windows login item: start the core, then exit without having shown anything */
async function runInBackground() {
  let logFile = fallbackLogFile(process.env, app.getPath('home'));
  const log = (line: string) => {
    mkdirSync(dirname(logFile), { recursive: true });
    appendFileSync(logFile, logLine(line));
  };
  let code = 1;
  try {
    const refused = reentered(process.env) ?? (portError ? `${BACKGROUND_FLAG}: ${portError}` : null);
    if (refused) {
      log(refused);
    } else {
      process.env[BACKGROUND_ENV] = '1';
      const c = await loadCore();
      logFile = c.logFile();
      const launcher = launcherPath(process.platform, process.execPath, process.resourcesPath);
      const installed = app.isPackaged && existsSync(launcher);
      if (installed) process.env.ALWEICE_HUB_LAUNCHER = launcher;
      code = await startInBackground(c, port, installed, log);
    }
  } catch (e) {
    try {
      log(`${BACKGROUND_FLAG}: ${e instanceof Error ? e.message : String(e)}`);
    } catch {
      report(e);
    }
  }
  app.exit(code);
}

// Not behind the single-instance lock: the window must still open while this runs, and this exits on its own
if (process.argv.includes(BACKGROUND_FLAG)) {
  void runInBackground();
} else if (portError) {
  dialog.showErrorBox('Alweice Hub', portError);
  app.exit(1);
} else if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', () => {
    if (!win) return;
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
  });
  app.on('window-all-closed', () => app.quit());
  void app.whenReady().then(start);
}
