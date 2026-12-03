import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { app, BrowserWindow, Menu, nativeImage, shell, Tray } from 'electron';
import { errorPage, locateCore, logFile, portArg, type Core } from './core.ts';
import { fill, stringsFor } from './strings.ts';

const here = dirname(fileURLToPath(import.meta.url));
const port = portArg(process.argv);
const hubUrl = `http://127.0.0.1:${port}`;

let win: BrowserWindow | null = null;
let tray: Tray | null = null;
let quitting = false;

function cli(core: Core, command: string): Promise<{ code: number; output: string }> {
  return new Promise((resolve) => {
    execFile(core.node, [core.cli, command, '--port', String(port)], { windowsHide: true, timeout: 60000 }, (err, stdout, stderr) => {
      const code = err ? (typeof err.code === 'number' ? err.code : 1) : 0;
      resolve({ code, output: (stderr || stdout || (err?.message ?? '')).trim() });
    });
  });
}

const core = () =>
  locateCore({ packaged: app.isPackaged, platform: process.platform, home: homedir(), localAppData: process.env.LOCALAPPDATA ?? '', repo: join(here, '..') });

async function ensureHub(): Promise<string | null> {
  const t = stringsFor(app.getLocale());
  const c = core();
  const missing = [c.cli, ...(app.isPackaged ? [c.node] : [])].find((p) => !existsSync(p));
  if (missing) return errorPage(t.missing, fill(t.missingDetail, { path: missing }));
  const r = await cli(c, 'start');
  if (r.code !== 0) return errorPage(t.failed, fill(t.failedDetail, { output: r.output, log: logFile(process.env, homedir()) }));
  return null;
}

async function showWindow() {
  if (!win) {
    win = new BrowserWindow({ width: 1280, height: 820, title: 'Alweice Agent Hub', icon: join(here, 'icon.png'), autoHideMenuBar: true });
    win.webContents.setWindowOpenHandler(({ url }) => {
      if (/^https?:\/\//.test(url)) void shell.openExternal(url);
      return { action: 'deny' };
    });
    win.webContents.on('will-navigate', (e, url) => {
      if (!url.startsWith(hubUrl)) e.preventDefault();
    });
    win.on('close', (e) => {
      if (quitting) return;
      e.preventDefault();
      win?.hide();
    });
  }
  win.show();
  win.focus();
  const failure = await ensureHub();
  if (failure) await win.loadURL(failure);
  else if (!win.webContents.getURL().startsWith(hubUrl)) await win.loadURL(hubUrl);
}

async function quit(stopHub: boolean) {
  if (stopHub) await cli(core(), 'stop');
  app.quit();
}

if (!app.requestSingleInstanceLock()) app.quit();
else {
  app.on('second-instance', () => void showWindow());
  app.on('before-quit', () => {
    quitting = true;
  });
  app.on('window-all-closed', () => {});
  app.on('activate', () => void showWindow());
  app.whenReady().then(() => {
    const t = stringsFor(app.getLocale());
    tray = new Tray(nativeImage.createFromPath(join(here, 'icon.png')));
    tray.setToolTip('Alweice Agent Hub');
    tray.setContextMenu(
      Menu.buildFromTemplate([
        { label: t.open, click: () => void showWindow() },
        { label: t.browser, click: () => void ensureHub().then((f) => (f ? showWindow() : shell.openExternal(hubUrl))) },
        { type: 'separator' },
        { label: t.quit, click: () => void quit(false) },
        { label: t.stopQuit, click: () => void quit(true) },
      ]),
    );
    tray.on('click', () => void showWindow());
    void showWindow();
  });
}
