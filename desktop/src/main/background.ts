import { join } from 'node:path';
import type { CoreApi } from '../core-api.ts';

/** The Windows login item starts the app with this; the core registers the same flag (core/src/launch.ts) */
export const BACKGROUND_FLAG = '--background';

/**
 * Starts the core like `alweice-hub start` and returns the exit code; failures go to the core's log, not to the screen.
 * installed: this copy's launcher exists, so the core knows the login item is this copy's. Without it the core would take
 * the login item for someone else's and run it, which is this app again.
 */
export async function startInBackground(
  core: Pick<CoreApi, 'ensure'>,
  port: number,
  installed: boolean,
  log: (line: string) => void,
): Promise<number> {
  if (!installed) {
    log(`${BACKGROUND_FLAG}: this copy is not installed (its launcher is missing); the core was not started`);
    return 1;
  }
  try {
    const r = await core.ensure({ port, mode: 'start' });
    if (r.ok) return 0;
    log(`${BACKGROUND_FLAG}: ${r.message}`);
  } catch (e) {
    log(`${BACKGROUND_FLAG}: ${e instanceof Error ? e.message : String(e)}`);
  }
  return 1;
}

export const logLine = (text: string, now: Date = new Date()): string => `${now.toISOString()} ${text}\n`;

/** Set for everything a --background run starts; the core passes it on when it runs the login item */
export const BACKGROUND_ENV = 'ALWEICE_HUB_BACKGROUND';

/**
 * Why this --background run must not start anything, or null. If the core took the login item for someone else's
 * (e.g. its path spelled differently) it would run it, which is this app again, and that run would do the same.
 */
export const reentered = (env: NodeJS.ProcessEnv): string | null =>
  env[BACKGROUND_ENV] ? `${BACKGROUND_FLAG}: started by another ${BACKGROUND_FLAG} run; not starting the login item again` : null;

/** The core's log when the core itself can't be loaded (core/src/config.ts) */
export const fallbackLogFile = (env: NodeJS.ProcessEnv, home: string): string =>
  join(env.HUB_DATA_DIR || join(home, '.alweice-hub'), 'logs', 'hub.log');
