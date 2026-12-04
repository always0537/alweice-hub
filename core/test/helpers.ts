import { spawn, type ChildProcess } from 'node:child_process';
import { createServer } from 'node:http';
import { fileURLToPath } from 'node:url';
import { kill } from '../src/proc.ts';

export const DIST = fileURLToPath(new URL('../dist/', import.meta.url));
export const CLI = `${DIST}cli.js`;

// Outside the OS ephemeral ranges, so other test files' port-0 listeners can't be handed a port a core here takes
export async function freePort(): Promise<number> {
  for (;;) {
    const port = 17000 + Math.floor(Math.random() * 3000);
    const s = createServer();
    const free = await new Promise<boolean>((r) => {
      s.once('error', () => r(false));
      s.listen(port, '127.0.0.1', () => r(true));
    });
    if (free) {
      await new Promise((r) => s.close(r));
      return port;
    }
  }
}

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export async function until(check: () => boolean | Promise<boolean>, ms: number, interval = 100): Promise<boolean> {
  const end = Date.now() + ms;
  for (;;) {
    if (await check()) return true;
    if (Date.now() >= end) return false;
    await sleep(interval);
  }
}

/** Tracks processes a test starts and ends them by pid */
export class Procs {
  readonly pids = new Set<number>();

  add(pid: number | undefined): void {
    if (pid) this.pids.add(pid);
  }

  spawn(cmd: string, args: string[], env: NodeJS.ProcessEnv): ChildProcess {
    const child = spawn(cmd, args, { env, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
    this.add(child.pid);
    return child;
  }

  killAll(): void {
    for (const pid of this.pids) kill(pid);
    this.pids.clear();
  }
}
