import { appendFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';

export const logLine = (text: string, now: Date = new Date()): string => `${now.toISOString()} ${text}\n`;

/** The core's log when the core itself can't be loaded (core/src/config.ts) */
export const fallbackLogFile = (env: NodeJS.ProcessEnv, home: string): string =>
  join(env.HUB_DATA_DIR || join(home, '.alweice-hub'), 'logs', 'hub.log');

/** Appends one timestamped line per line of text; never throws */
export function appendLog(file: string, text: string): void {
  try {
    mkdirSync(dirname(file), { recursive: true });
    appendFileSync(
      file,
      text
        .split(/\r?\n/)
        .filter((l) => l !== '')
        .map((l) => logLine(l))
        .join(''),
    );
  } catch (e) {
    console.error(e);
  }
}
