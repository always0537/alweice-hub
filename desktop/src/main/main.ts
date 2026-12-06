import { existsSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { app, BrowserWindow, dialog, ipcMain, net, Notification, powerMonitor } from 'electron';
import type { CoreApi } from '../core-api.ts';
import type { HubState } from '../hub-state.ts';
import { addToPath } from '../shell-profile.ts';
import { VERSION } from '../version.ts';
import { coreEnv, testHooks } from './core-policy.ts';
import { coreProcess, type CoreProcess } from './core-process.ts';
import { fakeState } from './fake.ts';
import { registerDragIpc, registerDragPrototype } from './drag-ipc.ts';
import { activateGate, launchMode, secondInstanceAction, type Mode } from './launch-mode.ts';
import { appBundlePath, launcherPath } from './location.ts';
import { appendLog, fallbackLogFile } from './log.ts';
import { choosePort, freePort } from './port.ts';
import { loginSetup, precheck } from './precheck.ts';
import { quitter } from './quit.ts';
import { availableNotice, failedNotice, notifier } from './notify.ts';
import { asset, createTray, type TrayHandle } from './tray.ts';
import { hubState, loadingState, withUpdate } from './state.ts';
import { readUpdateConfig } from './update-config.ts';
import { settleUpdate } from './update-result.ts';
import { createUpdater, requestUpdate, updaterEnabled, type UpdateEvent, type Updater, type UpdaterState } from './updater.ts';
import { dataDirOf, testUserData } from './user-data.ts';
import { restrictContents, webPreferences } from './window.ts';

// Equal to appId in electron-builder.yml and to the Start menu shortcut's, so Windows names notifications Alweice Hub
if (process.platform === 'win32') app.setAppUserModelId('com.alweice.hub');

// Before anything uses the profile: the single-instance lock and the session are keyed on this folder
const userData = testUserData(process.env, homedir());
if (userData) app.setPath('userData', userData);

const launch = launchMode(process.argv);
const hooks = testHooks(app.isPackaged, process.env);
const defaultPort = hooks.defaultPort ?? 7800;
const fixedPort = 'error' in launch ? null : launch.port;
let win: BrowserWindow | null = null;
let current: HubState = loadingState(fixedPort ?? defaultPort, VERSION);
let core: CoreApi | null = null;
let child: CoreProcess | null = null;
/** The desktop app's login item exists; read at start and whenever the window opens, not on every probe */
let atLogin = false;
const fake = fakeState(app.isPackaged, process.env);
let tray: TrayHandle | null = null;
let updater: Updater | null = null;
/** Removing an unfinished download, started when quitting begins */
let updaterStopped: Promise<void> = Promise.resolve();

const report = (e: unknown) => console.error(e instanceof Error ? (e.stack ?? e.message) : String(e));
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function log(text: string): void {
  appendLog(core ? core.logFile() : fallbackLogFile(process.env, homedir()), text);
}

// Measured on Windows: app.exit() run straight from boot's promise chain crashed a second copy with 0xC0000005
// about one time in three; from a timer it never did in 60 tries
const exitSoon = (code: number) => setTimeout(() => app.exit(code), 0);

const quit = quitter({
  halt: () => {
    if (updater) updaterStopped = updater.stop();
    child?.halt();
  },
  windowOpen: () => win !== null && !win.isDestroyed(),
  writeState: (patch) => core?.writeDesktopFile(patch),
  closeWindow: () => win?.destroy(),
  removeTray: () => {
    tray?.remove();
    tray = null;
  },
  stopCore: async () => {
    const [core] = await Promise.allSettled([child?.stop(), updaterStopped]);
    if (core.status === 'rejected') throw core.reason;
  },
  exit: exitSoon,
  log,
});

function coreDir(): string {
  return app.isPackaged ? join(process.resourcesPath, 'core', 'dist') : join(app.getAppPath(), '..', 'core', 'dist');
}

function send(state: HubState) {
  current = updater ? withUpdate(state, updater.state()) : state;
  if (win && !win.isDestroyed()) win.webContents.send('hub:state', current);
}

async function loadCore(): Promise<CoreApi> {
  const dir = coreDir();
  const [config, probe, stop, desktopFile, loginItem, npmCopy, updateFile, manifest, semver] = await Promise.all(
    [
      'config.js',
      'probe.js',
      'stop.js',
      'desktop-file.js',
      'service/desktop-login-item.js',
      'npm-copy.js',
      'update-file.js',
      'update-manifest.js',
      'semver.js',
    ].map((f) => import(pathToFileURL(join(dir, f)).href)),
  );
  return {
    logFile: config.logFile,
    stopHeader: config.STOP_HEADER,
    probe: (p: number) => probe.probe(p),
    stopCore: (p: number) => stop.stopCore(p),
    readDesktopFile: desktopFile.readDesktopFile,
    writeDesktopFile: desktopFile.writeDesktopFile,
    desktopLoginItem: {
      read: () => loginItem.desktopLoginItem.read(),
      register: (a: string, p?: number) => loginItem.desktopLoginItem.register(a, p),
      port: () => loginItem.desktopLoginItem.port(),
    },
    npmCopyPresent: (o: { pathDirs: string[]; exclude: string[] }) => npmCopy.npmCopyPresent(o),
    loginShellPath: npmCopy.loginShellPath,
    readUpdateFile: updateFile.readUpdateFile,
    writeUpdateFile: updateFile.writeUpdateFile,
    verifyManifest: manifest.verifyManifest,
    platformKey: manifest.platformKey,
    isNewer: semver.isNewer,
  };
}

/** Sends the window what it shows, from the core's latest probe */
function refresh() {
  if (fake || !core) return;
  const v = child?.view();
  send(
    hubState({
      port: v?.port ?? fixedPort ?? defaultPort,
      desktopVersion: VERSION,
      probe: v?.probe ?? null,
      coreAlive: v?.alive ?? false,
      startFailed: v?.startFailed ?? false,
      atLogin,
      log: core.logFile(),
    }),
  );
}

async function readAtLogin() {
  try {
    atLogin = core ? await core.desktopLoginItem.read() : false;
  } catch {
    atLogin = false;
  }
  refresh();
}

function startCore(c: CoreApi) {
  child = coreProcess({
    entry: hooks.coreEntry ?? join(coreDir(), 'desktop-core.js'),
    defaultPort,
    env: (p) => coreEnv(process.env, p, hooks.noParentPid ? null : process.pid),
    choosePort: () => choosePort(fixedPort, defaultPort, { probe: c.probe, stopCore: c.stopCore, freePort, log }),
    probe: c.probe,
    stopHeader: c.stopHeader,
    log,
    onAnswered: (p) => {
      try {
        c.writeDesktopFile({ port: p });
      } catch (e) {
        log(`desktop app: could not write desktop.json: ${message(e)}`);
      }
    },
    onChange: refresh,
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
  void readAtLogin();
}

/** Loads the core once; a failure is shown and ends the app */
async function getCore(): Promise<CoreApi | null> {
  if (core) return core;
  try {
    core = await loadCore();
    return core;
  } catch (e) {
    report(e);
    dialog.showErrorBox('Alweice Hub', `Alweice Hub could not load its core: ${message(e)}`);
    exitSoon(1);
    return null;
  }
}

async function boot(mode: Mode) {
  const launcher = launcherPath(process.platform, process.execPath, process.resourcesPath);
  const appPath = process.platform === 'darwin' ? appBundlePath(app.getPath('exe')) : process.execPath;
  const home = app.getPath('home');
  // The core is loaded only when the check needs it, so a second copy reaches the lock and leaves sooner
  let refused: Awaited<ReturnType<typeof precheck>>;
  try {
    refused = await precheck({
      platform: process.platform,
      isPackaged: app.isPackaged,
      appPath,
      home,
      launcherExists: existsSync(launcher),
      desktopJsonExists: existsSync(join(dataDirOf(process.env, homedir()), 'desktop.json')),
      npmInstalled: async () => {
        const c = await getCore();
        if (!c) throw new Error('the core could not be loaded');
        return c.npmCopyPresent({ pathDirs: await c.loginShellPath(), exclude: [appPath] });
      },
    });
  } catch (e) {
    // Without the core, getCore has shown the error and is ending the app
    if (!core) return;
    log(`desktop app: could not check for the npm version: ${message(e)}`);
    refused = null;
  }
  if (refused) {
    // A menu-bar-only app (LSUIElement) is not brought forward by its own dialog
    app.focus({ steal: true });
    dialog.showMessageBoxSync({ type: 'info', title: 'Alweice Hub', message: refused.message, buttons: ['OK'] });
    exitSoon(0);
    return;
  }

  if (!app.requestSingleInstanceLock()) {
    exitSoon(0);
    return;
  }
  // Before any await: a copy that finds the lock taken hands over at once, and Electron drops it without a listener
  const gate = activateGate(mode === 'background');
  app.on('second-instance', (_event, argv, _cwd, additionalData) => {
    const action = secondInstanceAction(argv, additionalData);
    if (action === 'quit') void quit.quit();
    else if (action === 'show' && !quit.quitting()) showWindow();
  });
  app.on('activate', () => {
    if (gate.activate() && !quit.quitting()) showWindow();
  });
  const c = await getCore();
  if (!c || quit.quitting()) return;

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

  const reopen = mode === 'resume' && c.readDesktopFile()?.windowOpen === true;
  try {
    c.writeDesktopFile({ app: process.execPath, pid: process.pid, startedAt: new Date(Date.now() - process.uptime() * 1000).toISOString(), port: null });
  } catch (e) {
    log(`desktop app: could not write desktop.json: ${message(e)}`);
  }

  if (fake) current = fake;
  else startCore(c);
  ipcMain.on('hub:refresh', () => send(current));
  ipcMain.on('hub:update', () => void requestUpdate(updater));
  registerDragIpc();
  if (hooks.dragPrototype) {
    try {
      registerDragPrototype(log);
    } catch (e) {
      log(`drag prototype: could not set up: ${message(e)}`);
    }
  }
  void readAtLogin();
  const lastUpdate = app.isPackaged
    ? settleUpdate({
        appVersion: app.getVersion(),
        platform: process.platform,
        now: () => new Date(),
        core: { readUpdateFile: c.readUpdateFile, writeUpdateFile: c.writeUpdateFile, logDir: dirname(c.logFile()) },
        tmpDir: tmpdir(),
        uid: process.getuid?.() ?? null,
        ...(process.platform === 'darwin' ? { appPath } : {}),
        setTimeout: (f, ms) => setTimeout(f, ms),
        log,
      }).failed
    : null;
  try {
    tray = createTray({ open: showWindow, quit: () => void quit.quit(), update: () => void requestUpdate(updater), log });
  } catch (e) {
    log(`desktop app: could not create the tray icon: ${message(e)}`);
  }
  startUpdater(c, lastUpdate);
  if (lastUpdate) notices.show(failedNotice(lastUpdate.log));
  if (mode === 'normal' || reopen) showWindow();
  gate.ready();
}

const notices = notifier(
  { isSupported: () => Notification.isSupported(), create: (n) => new Notification(n) },
  { open: () => !quit.quitting() && showWindow(), log },
);

function updateChanged(state: UpdaterState, event?: UpdateEvent) {
  log(`desktop app: update: ${state.phase}${'version' in state ? ` ${state.version}` : ''}`);
  tray?.setUpdate(state.phase === 'idle' ? undefined : { version: state.version, phase: state.phase });
  send(current);
  if (event?.notify === 'available') notices.show(availableNotice(event.version));
  else if (event?.notify === 'failed' && state.phase === 'failed') notices.show(failedNotice(state.log, state.reason));
}

function startUpdater(c: CoreApi, failed: { version: string; log: string } | null) {
  const config = readUpdateConfig(import.meta.dirname, log);
  if (!updaterEnabled(app.isPackaged, config, process.env)) return;
  updater = createUpdater({
    config,
    appVersion: app.getVersion(),
    platform: process.platform,
    arch: process.arch,
    fetch: (url, init) => net.fetch(url, init),
    now: () => new Date(),
    timers: {
      setTimeout: (f, ms) => setTimeout(f, ms),
      clearTimeout: (t) => clearTimeout(t as NodeJS.Timeout),
      setInterval: (f, ms) => setInterval(f, ms),
      clearInterval: (t) => clearInterval(t as NodeJS.Timeout),
    },
    powerMonitor,
    core: {
      readUpdateFile: c.readUpdateFile,
      writeUpdateFile: c.writeUpdateFile,
      verifyManifest: c.verifyManifest,
      platformKey: c.platformKey,
      isNewer: c.isNewer,
      logDir: dirname(c.logFile()),
    },
    log,
    onChange: updateChanged,
    failed,
    install: {
      tmpDir: tmpdir(),
      env: process.env,
      loginItemPort: () => c.desktopLoginItem.port(),
      mac: {
        appPath: appBundlePath(app.getPath('exe')),
        home: app.getPath('home'),
        pid: process.pid,
        swapScript: join(process.resourcesPath, 'swap.sh'),
        quit: () => void quit.quit(),
      },
    },
  });
  updateChanged(updater.state());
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
