import { spawn } from 'node:child_process';
import { appendFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { logFile } from './config.ts';
import { parseVersion } from './semver.ts';
import { spawnEnv } from './spawn-env.ts';
import { readUpdateFile, writeUpdateFile, type UpdateFile } from './update-file.ts';

export const DIST_TAGS_URL = 'https://registry.npmjs.org/-/package/@alweice0537%2Falweice-hub/dist-tags';
export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
const FIRST_CHECK_MS = 30 * 1000;
const LOOK_EVERY_MS = 10 * 60 * 1000;
const TIMEOUT_MS = 15000;
// Both src/ and dist/ sit directly under the package root
const CLI = fileURLToPath(new URL('../dist/cli.js', import.meta.url));

export const updateCheckEnabled = (env: NodeJS.ProcessEnv): boolean => env.HUB_UPDATE_CHECK !== 'off';

export function log(line: string): void {
  try {
    mkdirSync(dirname(logFile()), { recursive: true });
    appendFileSync(logFile(), `${new Date().toISOString()} update check: ${line}\n`);
  } catch {
    // Nowhere left to report it
  }
}

function save(patch: Partial<UpdateFile>): void {
  try {
    writeUpdateFile(patch);
  } catch (e) {
    log(`could not write update.json: ${(e as Error).message}`);
  }
}

/** True when there was never an attempt, the last one is CHECK_EVERY_MS old, or the clock went back past it */
export function checkDue(file: UpdateFile, now: Date): boolean {
  const at = file.attemptedAt ? Date.parse(file.attemptedAt) : NaN;
  const age = now.getTime() - at;
  return Number.isNaN(age) || age >= CHECK_EVERY_MS || age < 0;
}

export type CheckDeps = { fetch?: typeof fetch; now?: () => Date; timeoutMs?: number };

/** Asks npm for the `latest` tag once and records the attempt; never throws */
export async function checkNpm({ fetch: get = fetch, now = () => new Date(), timeoutMs = TIMEOUT_MS }: CheckDeps = {}): Promise<void> {
  const at = now().toISOString();
  // Recorded first, so a status meanwhile does not start another check
  save({ attemptedAt: at });
  const signal = AbortSignal.timeout(timeoutMs);
  // Ends at the timeout even if fetch or reading the body ignores the signal
  const timedOut = new Promise<never>((_, reject) => signal.addEventListener('abort', () => reject(new Error(`no answer within ${timeoutMs} ms`)), { once: true }));
  try {
    const latest = await Promise.race([
      (async () => {
        const res = await get(DIST_TAGS_URL, { signal, headers: { accept: 'application/json' } });
        if (!res.ok) throw new Error(`${DIST_TAGS_URL} answered ${res.status}`);
        const body: unknown = await res.json();
        return typeof body === 'object' && body !== null ? (body as Record<string, unknown>).latest : undefined;
      })(),
      timedOut,
    ]);
    if (typeof latest !== 'string' || !parseVersion(latest)) throw new Error(`latest is not x.y.z: ${JSON.stringify(latest)?.slice(0, 80)}`);
    save({ attemptedAt: at, checkedAt: at, latest });
  } catch (e) {
    log(`npm: ${(e as Error).message}`);
  }
}

type Timer = { unref?(): unknown };
export type ScheduleDeps = {
  check: () => Promise<void>;
  now?: () => Date;
  setTimeout?: (fn: () => void, ms: number) => Timer;
  setInterval?: (fn: () => void, ms: number) => Timer;
};

/** Checks 30 s after start, then looks every 10 minutes; reading the clock each time covers sleep and wake */
export function scheduleNpmCheck({
  check,
  now = () => new Date(),
  setTimeout: after = setTimeout,
  setInterval: every = setInterval,
}: ScheduleDeps): { stop(): void } {
  let stopped = false;
  let interval: Timer | undefined;
  const look = () => {
    if (!stopped && checkDue(readUpdateFile(), now())) void check();
  };
  const first = after(() => {
    look();
    if (stopped) return;
    interval = every(look, LOOK_EVERY_MS);
    interval.unref?.();
  }, FIRST_CHECK_MS);
  first.unref?.();
  return {
    stop() {
      stopped = true;
      clearTimeout(first as NodeJS.Timeout);
      clearInterval(interval as NodeJS.Timeout | undefined);
    },
  };
}

/** The hidden `_update-check` command: one check and done; cli.ts ends the process at the latest after 20 s */
export async function runUpdateCheck({ env = process.env, ...deps }: CheckDeps & { env?: NodeJS.ProcessEnv } = {}): Promise<void> {
  if (updateCheckEnabled(env)) await checkNpm(deps);
}

export type BackgroundDeps = { spawn?: typeof spawn; env?: NodeJS.ProcessEnv; now?: Date; cli?: string };

/**
 * When the record is stale, starts `_update-check` in a process of its own and returns at once, so status
 * never waits for the network. Checks whether or not a core runs: the running one may predate this check.
 */
export function startBackgroundCheck(file: UpdateFile, { spawn: start = spawn, env = process.env, now = new Date(), cli = CLI }: BackgroundDeps = {}): boolean {
  if (!updateCheckEnabled(env) || !checkDue(file, now)) return false;
  try {
    // windowsHide: a detached child on Windows gets a console window of its own otherwise
    const child = start(process.execPath, [cli, '_update-check'], { detached: true, stdio: 'ignore', windowsHide: true, env: spawnEnv(env) });
    child.on('error', (e) => log(`could not start the background check: ${e.message}`));
    child.unref();
    return true;
  } catch (e) {
    log(`could not start the background check: ${(e as Error).message}`);
    return false;
  }
}
