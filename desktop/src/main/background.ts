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
