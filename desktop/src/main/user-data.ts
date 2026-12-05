import { join } from 'node:path';

/** The same rule as the core's dataDir(); main needs it before the core is loaded */
export const dataDirOf = (env: NodeJS.ProcessEnv, home: string): string => env.HUB_DATA_DIR || join(home, '.alweice-hub');

/**
 * With HUB_DATA_DIR or HUB_SERVICE_NAME set (tests), Electron's own data goes under the data folder, so a test copy
 * neither shares the single-instance lock nor the profile of the app the user runs.
 */
export function testUserData(env: NodeJS.ProcessEnv, home: string): string | null {
  if (!env.HUB_DATA_DIR && !env.HUB_SERVICE_NAME) return null;
  return join(dataDirOf(env, home), 'electron');
}
