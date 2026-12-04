import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { app, BrowserWindow, dialog, ipcMain } from 'electron';
import type { CoreApi, StatusJson } from '../core-api.ts';
import type { HubState } from '../hub-state.ts';
import { addToPath } from '../shell-profile.ts';
import { VERSION } from '../version.ts';
import { coreEnv, testHooks } from './core-policy.ts';
import { coreProcess, type CoreProcess } from './core-process.ts';
import { fakeState } from './fake.ts';
import { activateGate, launchMode, secondInstanceAction, type Mode } from './launch-mode.ts';
import { appBundlePath, launcherPath } from './location.ts';
import { appendLog, fallbackLogFile } from './log.ts';
import { choosePort, freePort } from './port.ts';
import { loginSetup, precheck } from './precheck.ts';
import { quitter } from './quit.ts';
import { asset, createTray } from './tray.ts';
import { hubState, loadingState } from './state.ts';
import { dataDirOf, testUserData } from './user-data.ts';
import { restrictContents, webPreferences } from './window.ts';

const POLL_MS = 5000;

// Before anything uses the profile: the single-instance lock and the session are keyed on this folder
const userData = testUserData(process.env, homedir());
if (userData) app.setPath('userData', userData);

const launch = launchMode(process.argv);
const hooks = testHooks(app.isPackaged, process.env);
const defaultPort = hooks.defaultPort ?? 7800;
const fixedPort = 'error' in launch ? null : launch.port;
/** The port of the current core */
let port = fixedPort ?? defaultPort;
let win: BrowserWindow | null = null;
let current: HubState = loadingState(port, VERSION);
let core: CoreApi | null = null;
let child: CoreProcess | null = null;
let polling = false;
let pollAgain = false;
let pollTimer: NodeJS.Timeout | null = null;
let tray: { remove(): void } | null = null;

const report = (e: unknown) => console.error(e instanceof Error ? (e.stack ?? e.message) : String(e));

function log(text: string): void {
  appendLog(core ? core.logFile() : fallbackLogFile(process.env, homedir()), text);
}

const quit = quitter({
  halt: () => {
    if (pollTimer) clearInterval(pollTimer);
    child?.halt();
  },
  windowOpen: () => win !== null && !win.isDestroyed(),
  writeState: (patch) => core?.writeDesktopFile(patch),
  closeWindow: () => win?.destroy(),
  removeTray: () => {
    tray?.remove();
    tray = null;
  },
  stopCore: async () => child?.stop(),
  exit: (code) => app.exit(code),
  log,
});

function coreDir(): string {
  return app.isPackaged ? join(process.resourcesPath, 'core', 'dist') : join(app.getAppPath(), '..', 'core', 'dist');
}

function send(state: HubState) {
  current = state;
  if (win && !win.isDestroyed()) win.webContents.send('hub:state', state);
}

async function loadCore(): Promise<CoreApi> {
  const dir = coreDir();
  const [status, config, probe, stop, desktopFile, loginItem, npmCopy] = await Promise.all(
    ['status.js', 'config.js', 'probe.js', 'stop.js', 'desktop-file.js', 'service/desktop-login-item.js', 'npm-copy.js'].map(
      (f) => import(pathToFileURL(join(dir, f)).href),
    ),
  );
  return {
    getStatus: status.getStatus,
    logFile: config.logFile,
    stopHeader: config.STOP_HEADER,
    probe: (p: number) => probe.probe(p),
    stopCore: (p: number) => stop.stopCore(p),
    readDesktopFile: desktopFile.readDesktopFile,
    writeDesktopFile: desktopFile.writeDesktopFile,
    desktopLoginItem: {
      read: () => loginItem.desktopLoginItem.read(),
      register: (a: string, p?: number) => loginItem.desktopLoginItem.register(a, p),
    },
    npmCopyPresent: (o: { pathDirs: string[]; exclude: string[] }) => npmCopy.npmCopyPresent(o),
    loginShellPath: npmCopy.loginShellPath,
  };
}

async function poll() {
  if (!win || quit.quitting()) return;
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
    send(hubState({ port, desktopVersion: VERSION, status, ensure: null, wrongLocation: false, notInstalled: false }));
  } finally {
    polling = false;
  }
  if (pollAgain) {
    pollAgain = false;
    await poll();
  }
}

function startCore(c: CoreApi) {
  child = coreProcess({
    entry: hooks.coreEntry ?? join(coreDir(), 'desktop-core.js'),
    env: (p) => coreEnv(process.env, p, hooks.noParentPid ? null : process.pid),
    choosePort: () => choosePort(fixedPort, defaultPort, { probe: c.probe, stopCore: c.stopCore, freePort, log }),
    probe: c.probe,
    stopHeader: c.stopHeader,
    log,
    onAnswered: (p) => {
      port = p;
      try {
        c.writeDesktopFile({ port: p });
      } catch (e) {
        log(`desktop app: could not write desktop.json: ${e instanceof Error ? e.message : String(e)}`);
      }
      void poll();
    },
    onChange: () => {},
  });
  child.start();
}

/** Opens the status window, or brings it to the front */
function showWindow() {
  if (win && !win.isDestroyed()) {
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
    return;
  }
  win = new BrowserWindow({
    width: 640,
    height: 400,
    title: 'Alweice Hub',
    autoHideMenuBar: true,
    // macOS shows the app's own icon
    ...(process.platform === 'darwin' ? {} : { icon: asset('icon.png') }),
    webPreferences: webPreferences(join(import.meta.dirname, '..', 'preload', 'preload.cjs')),
  });
  restrictContents(win.webContents);
  win.webContents.on('did-finish-load', () => send(current));
  win.on('closed', () => {
    win = null;
    app.dock?.hide();
  });
  void win.loadFile(join(import.meta.dirname, '..', 'renderer', 'index.html'));
  app.dock?.show();
  void poll();
}

async function boot(mode: Mode) {
  try {
    core = await loadCore();
  } catch (e) {
    report(e);
    dialog.showErrorBox('Alweice Hub', `Alweice Hub could not load its core: ${e instanceof Error ? e.message : String(e)}`);
    app.exit(1);
    return;
  }
  const launcher = launcherPath(process.platform, process.execPath, process.resourcesPath);
  const appPath = process.platform === 'darwin' ? appBundlePath(app.getPath('exe')) : process.execPath;
  const home = app.getPath('home');
  const c = core;
  const refused = await precheck({
    platform: process.platform,
    isPackaged: app.isPackaged,
    appPath,
    home,
    launcherExists: existsSync(launcher),
    desktopJsonExists: existsSync(join(dataDirOf(process.env, homedir()), 'desktop.json')),
    npmInstalled: async () => c.npmCopyPresent({ pathDirs: await c.loginShellPath(), exclude: [appPath] }),
  });
  if (refused) {
    dialog.showMessageBoxSync({ type: 'info', title: 'Alweice Hub', message: refused.message, buttons: ['OK'] });
    app.exit(0);
    return;
  }

  if (!app.requestSingleInstanceLock()) {
    app.exit(0);
    return;
  }
  const gate = activateGate(mode === 'background');
  app.on('second-instance', (_event, argv, _cwd, additionalData) => {
    const action = secondInstanceAction(argv, additionalData);
    if (action === 'quit') void quit.quit();
    else if (action === 'show' && !quit.quitting()) showWindow();
  });
  app.on('activate', () => {
    if (gate.activate() && !quit.quitting()) showWindow();
  });

  await loginSetup({
    platform: process.platform,
    isPackaged: app.isPackaged,
    appPath,
    port: fixedPort,
    launcher,
    home,
    register: c.desktopLoginItem.register,
    addToPath,
    log,
  });
  if (quit.quitting()) return;

  const reopen = mode === 'resume' && core.readDesktopFile()?.windowOpen === true;
  try {
    core.writeDesktopFile({ app: process.execPath, pid: process.pid, startedAt: new Date(Date.now() - process.uptime() * 1000).toISOString(), port: null });
  } catch (e) {
    log(`desktop app: could not write desktop.json: ${e instanceof Error ? e.message : String(e)}`);
  }

  const fake = fakeState(app.isPackaged, process.env);
  if (fake) {
    current = fake;
    ipcMain.on('hub:refresh', () => send(fake));
  } else {
    startCore(core);
    ipcMain.on('hub:refresh', () => void poll());
    pollTimer = setInterval(() => void poll(), POLL_MS);
  }
  try {
    tray = createTray({ open: showWindow, quit: () => void quit.quit() });
  } catch (e) {
    log(`desktop app: could not create the tray icon: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (mode === 'normal' || reopen) showWindow();
  gate.ready();
}

if ('error' in launch) {
  dialog.showErrorBox('Alweice Hub', launch.error);
  app.exit(1);
} else if (launch.mode === 'quit') {
  // Tells the running copy to quit through the lock's data, not argv; this copy leaves either way
  app.requestSingleInstanceLock({ quit: true });
  app.exit(0);
} else {
  const mode = launch.mode;
  // Closing the window leaves the app running; without a listener Electron would quit
  app.on('window-all-closed', () => {});
  // Cmd+Q and the Dock's Quit on macOS
  app.on('before-quit', (event) => {
    if (quit.quitting()) return;
    event.preventDefault();
    void quit.quit();
  });
  void app.whenReady().then(() => boot(mode));
}
