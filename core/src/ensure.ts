import { spawn } from 'node:child_process';
import { closeSync, mkdirSync, openSync } from 'node:fs';
import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { DEFAULT_PORT, logFile } from './config.ts';
import { probe } from './probe.ts';
import { decideRestart, type Action } from './restart.ts';
import { portArgs } from './service/types.ts';
import { spawnEnv } from './spawn-env.ts';
import { url } from './status.ts';
import { stopCore } from './stop.ts';
import { VERSION } from './version.ts';
import { waitFor } from './wait.ts';

export type EnsureResult = { ok: true; action: Action; message: string } | { ok: false; reason: 'foreign' | 'start-failed'; message: string; log: string };

// Both src/ and dist/ sit directly under the package root; only dist/ has JavaScript
const CLI = fileURLToPath(new URL('../dist/cli.js', import.meta.url));
const START_MS = 15000;

function openLog(): number {
  mkdirSync(dirname(logFile()), { recursive: true });
  return openSync(logFile(), 'a');
}

function spawnSelf(port: number) {
  const log = openLog();
  try {
    const child = spawn(process.execPath, [CLI, 'run', ...portArgs(port, DEFAULT_PORT)], {
      detached: true,
      windowsHide: true,
      stdio: ['ignore', log, log],
      env: spawnEnv(),
    });
    // A failed spawn shows up as the core not answering
    child.on('error', () => {});
    child.unref();
  } finally {
    closeSync(log);
  }
}

async function waitRunning(port: number): Promise<boolean> {
  return (await waitFor(port, 'running', START_MS)).state === 'running';
}

/** `alweice-hub start` of the npm copy: runs this copy's core in the background unless it already runs */
export async function ensure({ port }: { port: number }): Promise<EnsureResult> {
  const running = await probe(port);
  const action = decideRestart(running, VERSION);
  const log = logFile();
  const fail = (reason: 'foreign' | 'start-failed', message: string): EnsureResult => ({ ok: false, reason, message, log });

  async function startSelf(): Promise<EnsureResult> {
    try {
      spawnSelf(port);
    } catch (e) {
      return fail('start-failed', `The core did not start: ${(e as Error).message}. See ${log}`);
    }
    if (!(await waitRunning(port))) return fail('start-failed', `The core did not start on port ${port}. See ${log}`);
    return { ok: true, action, message: `Running: ${url(port)}` };
  }

  switch (action) {
    case 'foreign':
      return fail('foreign', `Port ${port} is used by another program.`);
    case 'none':
      return { ok: true, action, message: `Already running: ${url(port)}` };
    case 'start-self':
      return startSelf();
    case 'restart-self': {
      const stopped = await stopCore(port);
      if (!stopped.ok) return fail('start-failed', stopped.message);
      return startSelf();
    }
  }
}
