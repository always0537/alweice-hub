import { mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { allowedBaseUrl } from '../src/main/update-config.ts';

const DESKTOP = join(import.meta.dirname, '..');
export const DEFAULT_BASE_URL = 'https://github.com/always0537/alweice-hub/releases/';
export const DEFAULT_PUBLIC_KEY_FILE = join(DESKTOP, 'update', 'public-key.pem');
export const OUT_FILE = join(DESKTOP, 'dist', 'main', 'update-config.json');

export type UpdateConfigFile = { baseUrl: string; publicKey: string; autoInstall?: true };

/**
 * dist/main/update-config.json: the only place the packaged app gets its release address and public key from.
 * The environment is read here, at build time, and never by the app.
 */
export function makeUpdateConfig({ env, readFile }: { env: NodeJS.ProcessEnv; readFile: (file: string) => string }): UpdateConfigFile {
  const base = env.ALWEICE_UPDATE_BASE_URL || DEFAULT_BASE_URL;
  // The app would turn updates off for any other address, so the build refuses it
  if (!allowedBaseUrl(base)) throw new Error(`ALWEICE_UPDATE_BASE_URL must be https, or http://127.0.0.1 for tests: ${base}`);
  const config: UpdateConfigFile = {
    baseUrl: base.endsWith('/') ? base : `${base}/`,
    publicKey: readFile(env.ALWEICE_UPDATE_PUBLIC_KEY_FILE || DEFAULT_PUBLIC_KEY_FILE).replace(/\r\n?/g, '\n'),
  };
  if (env.ALWEICE_UPDATE_TEST_AUTO_INSTALL === '1') config.autoInstall = true;
  return config;
}

// Not import.meta.main, which Node 24.0 and 24.1 do not have
if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) {
  const config = makeUpdateConfig({ env: process.env, readFile: (f) => readFileSync(f, 'utf8') });
  mkdirSync(join(OUT_FILE, '..'), { recursive: true });
  writeFileSync(OUT_FILE, `${JSON.stringify(config, null, 2)}\n`);
  console.log(`Wrote ${OUT_FILE} (${config.baseUrl}${config.autoInstall ? ', autoInstall' : ''})`);
}
