import { join } from 'node:path';

/**
 * With HUB_DATA_DIR or HUB_SERVICE_NAME set (tests), Electron's own data goes under the data folder, so a test copy
 * neither shares the single-instance lock nor the profile of the app the user runs. Same rule as the core's dataDir().
 */
export function testUserData(env: NodeJS.ProcessEnv, home: string): string | null {
  if (!env.HUB_DATA_DIR && !env.HUB_SERVICE_NAME) return null;
  return join(env.HUB_DATA_DIR || join(home, '.alweice-hub'), 'electron');
}
