import { spawn } from 'node:child_process';
import { closeSync, mkdirSync, openSync } from 'node:fs';
import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { DEFAULT_PORT, logFile } from './config.ts';
import { sameLaunch, selfLaunch } from './launch.ts';
import { probe } from './probe.ts';
import { decideRestart, type Action, type Mode, type Registered } from './restart.ts';
import { serviceManager } from './service/index.ts';
import { portArgs, type ServiceManager } from './service/types.ts';
import { appCommand, readRunValue } from './service/windows.ts';
import { spawnEnv } from './spawn-env.ts';
import { url } from './status.ts';
import { stopCore } from './stop.ts';
import { VERSION } from './version.ts';
import { waitFor } from './wait.ts';

export type EnsureResult =
  | { ok: true; action: Action; message: string }
  | { ok: false; reason: 'foreign' | 'start-failed' | 'autostart-failed'; message: string; log: string };

// Both src/ and dist/ sit directly under the package root; only dist/ has JavaScript
const CLI = fileURLToPath(new URL('../dist/cli.js', import.meta.url));
const START_MS = 15000;

function openLog(): number {
  mkdirSync(dirname(logFile()), { recursive: true });
  return openSync(logFile(), 'a');
}

function spawnSelf(port: number) {
  const env = spawnEnv();
  if (process.versions.electron) env.ELECTRON_RUN_AS_NODE = '1';
  // The desktop's --background run marks itself so a login item it runs can't loop; the core must not carry the mark
  delete env.ALWEICE_HUB_BACKGROUND;
  const log = openLog();
  try {
    const child = spawn(process.execPath, [CLI, 'run', ...portArgs(port, DEFAULT_PORT)], {
      detached: true,
      windowsHide: true,
      stdio: ['ignore', log, log],
      env,
    });
    // A failed spawn shows up as the core not answering
    child.on('error', () => {});
    child.unref();
  } finally {
    closeSync(log);
  }
}

/** Runs the Run value as Windows would at logon; returns a function to call once the core answers */
async function spawnRunValue(): Promise<() => void> {
  const value = await readRunValue();
  if (value === null) throw new Error('The login item is gone.');
  const app = appCommand(value);
  if (app) {
    const [exe, ...args] = app;
    const child = spawn(exe!, args, { detached: true, windowsHide: true, stdio: 'ignore', env: spawnEnv() });
    child.on('error', () => {});
    child.unref();
    return () => {};
  }
  // cmd /s strips the outermost quotes, so the whole line gets one more pair
  const child = spawn('cmd.exe', ['/d', '/s', '/c', `"${value}"`], {
    detached: true,
    windowsHide: true,
    windowsVerbatimArguments: true,
    // Measured: conhost --headless ends its console as soon as its stdin reaches EOF, killing `start`
    // before it launches the core. The detached core survives stdin closing afterwards.
    stdio: ['pipe', 'ignore', 'ignore'],
    env: spawnEnv(),
  });
  child.unref();
  child.on('error', () => {});
  child.stdin?.on('error', () => {});
  return () => child.stdin?.end();
}

/** Starts the copy the macOS or Linux login item names, as the login item would */
function spawnRegistered(argv: string[], port: number) {
  const [exe, ...args] = argv;
  const env = spawnEnv();
  delete env.ALWEICE_HUB_BACKGROUND;
  const log = openLog();
  try {
    const child = spawn(exe!, [...args, 'run', ...portArgs(port, DEFAULT_PORT)], { detached: true, stdio: ['ignore', log, log], env });
    child.on('error', () => {});
    child.unref();
  } finally {
    closeSync(log);
  }
}

async function waitRunning(port: number): Promise<boolean> {
  return (await waitFor(port, 'running', START_MS)).state === 'running';
}

export async function ensure({ port, mode }: { port: number; mode: Mode }): Promise<EnsureResult> {
  const manager: ServiceManager = serviceManager();
  const available = await manager.available();
  const launch = selfLaunch();
  const reg = available ? await manager.registered() : null;
  const registered: Registered = reg === null ? 'none' : sameLaunch(reg, launch.argv) ? 'self' : 'other';
  const running = await probe(port);
  const action = decideRestart(mode, registered, running, VERSION);
  const log = logFile();
  const lines: string[] = [];
  const fail = (reason: 'foreign' | 'start-failed' | 'autostart-failed', message: string): EnsureResult => ({
    ok: false,
    reason,
    message: [...lines, message].join('\n'),
    log,
  });
  const done = (message: string): EnsureResult => ({ ok: true, action, message: [...lines, message].join('\n') });

  const regPort = available ? await manager.registeredPort() : null;
  let autostartError: string | null = null;

  async function register() {
    if (!available) {
      lines.push(`This machine can't start the core at login (no ${manager.name}).`);
      return;
    }
    try {
      // The login item moves to this port; the core it started on the old one would keep running
      if (regPort !== null && regPort !== port) {
        const old = await stopCore(regPort);
        if (!old.ok) throw new Error(`${old.message} The login item stays on port ${regPort}.`);
      }
      await manager.install(launch, port);
      lines.push(`Starts at login (${manager.name}).`);
    } catch (e) {
      autostartError = `Could not register the core to start at login: ${(e as Error).message}`;
    }
  }

  async function startSelf(): Promise<string | null> {
    try {
      spawnSelf(port);
    } catch (e) {
      return `The core did not start: ${(e as Error).message}. See ${log}`;
    }
    return (await waitRunning(port)) ? null : `The core did not start on port ${port}. See ${log}`;
  }

  async function startRegistered(): Promise<string | null> {
    if (regPort !== port) return `The login item starts the core on port ${regPort}, not ${port}.`;
    let release = () => {};
    try {
      if (process.platform === 'win32') release = await spawnRunValue();
      else spawnRegistered(reg!, port);
    } catch (e) {
      return `The login item did not start: ${(e as Error).message}. See ${log}`;
    }
    const up = await waitRunning(port);
    release();
    return up ? null : `The core started by the login item is not answering on port ${port}. See ${log}`;
  }

  function finish(startError: string | null): EnsureResult {
    if (startError) return fail('start-failed', [autostartError, startError].filter(Boolean).join('\n'));
    if (autostartError) return fail('autostart-failed', `${autostartError}\nRunning: ${url(port)}`);
    return done(`Running: ${url(port)}`);
  }

  switch (action) {
    case 'foreign':
      return fail('foreign', `Port ${port} is used by another program.`);
    case 'none':
      return done(`Already running: ${url(port)}`);
    case 'start-self':
      return finish(await startSelf());
    case 'restart-self': {
      const stopped = await stopCore(port);
      if (!stopped.ok) return fail('start-failed', stopped.message);
      return finish(await startSelf());
    }
    case 'install-self': {
      if (running.state === 'running') {
        const stopped = await stopCore(port);
        if (!stopped.ok) return fail('start-failed', stopped.message);
      }
      await register();
      return finish(await startSelf());
    }
    case 'register-self':
      await register();
      if (autostartError) return fail('autostart-failed', autostartError);
      return done(`Already running: ${url(port)}`);
    case 'start-registered':
      return finish(await startRegistered());
  }
}
