import type { CoreApi } from '../core-api.ts';

/** The Windows login item starts the app with this; the core registers the same flag (core/src/launch.ts) */
export const BACKGROUND_FLAG = '--background';

/** Starts the core like `alweice-hub start` and returns the exit code; failures go to the core's log, not to the screen */
export async function startInBackground(core: Pick<CoreApi, 'ensure'>, port: number, log: (line: string) => void): Promise<number> {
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
