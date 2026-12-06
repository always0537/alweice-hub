import { appendFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import { logFile } from './config.ts';
import { parseVersion } from './semver.ts';
import { readUpdateFile, writeUpdateFile, type UpdateFile } from './update-file.ts';

export const DIST_TAGS_URL = 'https://registry.npmjs.org/-/package/@alweice0537%2Falweice-hub/dist-tags';
export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
const FIRST_CHECK_MS = 30 * 1000;
const LOOK_EVERY_MS = 10 * 60 * 1000;
const TIMEOUT_MS = 15000;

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
    save({ attemptedAt: at });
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
