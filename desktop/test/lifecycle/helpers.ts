import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { get, request } from 'node:http';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { inject } from 'vitest';

export const DESKTOP = join(import.meta.dirname, '..', '..');
export const REPO = join(DESKTOP, '..');
export const SERVICE = 'alweice-hub-test-s2';
/** The tests never touch 7800, the port of the user's own core */
export const PORT = 7801;

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export async function until(check: () => boolean | Promise<boolean>, ms: number, interval = 200): Promise<boolean> {
  const end = Date.now() + ms;
  for (;;) {
    if (await check()) return true;
    if (Date.now() >= end) return false;
    await sleep(interval);
  }
}

export function alive(pid: number | null | undefined): boolean {
  if (!pid) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return (e as NodeJS.ErrnoException).code === 'EPERM';
  }
}

function killPid(pid: number): void {
  try {
    if (process.platform === 'win32') process.kill(pid);
    else process.kill(pid, 'SIGKILL');
  } catch {
    // Already gone
  }
}

/** Every process below pid, found through the parent pids the OS reports */
export function descendants(pid: number): number[] {
  let text: string;
  try {
    text =
      process.platform === 'win32'
        ? execFileSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId)" }'], {
            encoding: 'utf8',
            windowsHide: true,
          })
        : execFileSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8' });
  } catch {
    return [];
  }
  const children = new Map<number, number[]>();
  for (const line of text.split(/\r?\n/)) {
    const m = /^\s*(\d+)\s+(\d+)\s*$/.exec(line);
    if (!m) continue;
    const [c, p] = [Number(m[1]), Number(m[2])];
    if (c === p) continue;
    children.set(p, [...(children.get(p) ?? []), c]);
  }
  const out: number[] = [];
  const queue = [pid];
  while (queue.length > 0) {
    for (const c of children.get(queue.shift()!) ?? []) {
      if (out.includes(c)) continue;
      out.push(c);
      queue.push(c);
    }
  }
  return out;
}

export type HubInfo = { pid: number; version: string; api: number; dataDir: string };

/** GET /api/hub on 127.0.0.1:port, or null when nothing answers within a second */
export function hub(port: number): Promise<HubInfo | null> {
  return new Promise((resolve) => {
    const req = get({ host: '127.0.0.1', port, path: '/api/hub', agent: false }, (res) => {
      let text = '';
      res.setEncoding('utf8');
      res.on('data', (c: string) => (text += c));
      res.on('end', () => {
        try {
          const body = JSON.parse(text);
          resolve(res.statusCode === 200 && body?.name === 'alweice-hub' ? body : null);
        } catch {
          resolve(null);
        }
      });
    });
    req.setTimeout(1000, () => req.destroy());
    req.on('error', () => resolve(null));
  });
}

export function postStop(port: number, headers: Record<string, string> = {}): Promise<number | null> {
  return new Promise((resolve) => {
    const req = request({ host: '127.0.0.1', port, method: 'POST', path: '/api/hub/stop', headers, agent: false }, (res) => {
      res.resume();
      resolve(res.statusCode ?? null);
    });
    req.setTimeout(2000, () => req.destroy());
    req.on('error', () => resolve(null));
    req.end();
  });
}

export function portFree(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const s = createServer();
    s.once('error', () => resolve(false));
    s.listen(port, '127.0.0.1', () => s.close(() => resolve(true)));
  });
}

function readJson<T>(file: string): T | null {
  try {
    return JSON.parse(readFileSync(file, 'utf8')) as T;
  } catch {
    return null;
  }
}

export type DesktopFile = { app: string; pid: number | null; startedAt: string | null; port: number | null; windowOpen: boolean };

/** A user of the app with a data folder of their own */
export class User {
  readonly dir = mkdtempSync(join(tmpdir(), 'alweice-hub-lifecycle-'));
  readonly env: NodeJS.ProcessEnv;

  constructor(extra: NodeJS.ProcessEnv = {}) {
    const env: NodeJS.ProcessEnv = { ...process.env, HUB_DATA_DIR: this.dir, HUB_SERVICE_NAME: SERVICE, ...extra };
    delete env.ELECTRON_RUN_AS_NODE;
    delete env.ALWEICE_HUB_LAUNCHER;
    this.env = env;
  }

  log(): string {
    const file = join(this.dir, 'logs', 'hub.log');
    return existsSync(file) ? readFileSync(file, 'utf8') : '';
  }

  corePid(): number | null {
    return readJson<{ pid: number }>(join(this.dir, 'core.json'))?.pid ?? null;
  }

  desktopFile(): DesktopFile | null {
    return readJson<DesktopFile>(join(this.dir, 'desktop.json'));
  }
}

/** Starts copies of the unpackaged app and ends every process they started, by pid */
export class Apps {
  private readonly pids = new Set<number>();
  private readonly users: User[] = [];
  readonly output = new Map<number, string>();

  user(extra: NodeJS.ProcessEnv = {}): User {
    const u = new User(extra);
    this.users.push(u);
    return u;
  }

  /** Also ended at cleanup */
  track(pid: number | null | undefined): void {
    if (pid) this.pids.add(pid);
  }

  start(user: User, args: string[]): ChildProcess {
    // Without a chrome-sandbox set up by root, Electron on Linux aborts unless this is on the command line
    const all = [DESKTOP, ...args, ...(process.platform === 'linux' ? ['--no-sandbox'] : [])];
    const child = spawn(inject('electron'), all, { env: user.env, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
    child.on('error', () => {});
    const pid = child.pid!;
    this.track(pid);
    this.output.set(pid, '');
    const keep = (c: Buffer) => this.output.set(pid, (this.output.get(pid) ?? '') + String(c));
    child.stdout?.on('data', keep);
    child.stderr?.on('data', keep);
    return child;
  }

  async cleanup(): Promise<void> {
    const all = new Set<number>();
    for (const pid of this.pids) {
      for (const d of descendants(pid)) all.add(d);
      all.add(pid);
    }
    for (const u of this.users) {
      const core = u.corePid();
      if (core) all.add(core);
      const app = u.desktopFile()?.pid;
      if (app && this.pids.has(app)) all.add(app);
    }
    for (const pid of all) killPid(pid);
    await until(() => [...all].every((p) => !alive(p)), 5000);
    for (const u of this.users.splice(0)) {
      try {
        rmSync(u.dir, { recursive: true, force: true });
      } catch {
        // Windows may still hold a file for a moment
      }
    }
    this.pids.clear();
    this.output.clear();
  }
}

/** The pages the app's window shows, through the remote debugging port */
export async function pages(debugPort: number): Promise<{ type: string; title: string; url: string; webSocketDebuggerUrl?: string }[] | null> {
  return new Promise((resolve) => {
    const req = get({ host: '127.0.0.1', port: debugPort, path: '/json', agent: false }, (res) => {
      let text = '';
      res.setEncoding('utf8');
      res.on('data', (c: string) => (text += c));
      res.on('end', () => {
        try {
          resolve(JSON.parse(text));
        } catch {
          resolve(null);
        }
      });
    });
    req.setTimeout(1000, () => req.destroy());
    req.on('error', () => resolve(null));
  });
}

export const windows = async (debugPort: number) => ((await pages(debugPort)) ?? []).filter((p) => p.type === 'page');

export function kill(pid: number): void {
  killPid(pid);
}

/** Runs a script in the window's page through the remote debugging protocol; its value when it is a string */
export async function evaluate(debugPort: number, expression: string): Promise<string | undefined> {
  const page = (await windows(debugPort))[0];
  if (!page?.webSocketDebuggerUrl) throw new Error('no window to run the script in');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  let sent = false;
  return new Promise<string | undefined>((resolve, reject) => {
    ws.onopen = () => {
      ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression } }));
      sent = true;
    };
    ws.onmessage = (m) => {
      ws.close();
      const value: unknown = JSON.parse(String(m.data))?.result?.result?.value;
      resolve(typeof value === 'string' ? value : undefined);
    };
    ws.onclose = () => resolve(undefined);
    // A script that closes the window drops the connection before it answers
    ws.onerror = () => (sent ? resolve(undefined) : reject(new Error(`could not connect to ${page.webSocketDebuggerUrl}`)));
  });
}
