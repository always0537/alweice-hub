import { readFileSync } from 'node:fs';
import { join } from 'node:path';

export type UpdateConfig = { baseUrl: string; publicKey: string; autoInstall: boolean };

/** Plain http only to this machine, for the test release server */
export function allowedBaseUrl(text: string): boolean {
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return false;
  }
  return url.protocol === 'https:' || (url.protocol === 'http:' && url.hostname === '127.0.0.1');
}

/** dir/update-config.json, written at build time; null (and a log line) when it is missing or unusable */
export function readUpdateConfig(dir: string, log: (text: string) => void = () => {}): UpdateConfig | null {
  const file = join(dir, 'update-config.json');
  let raw: unknown;
  try {
    raw = JSON.parse(readFileSync(file, 'utf8'));
  } catch (e) {
    log(`desktop app: updates are off: could not read ${file}: ${e instanceof Error ? e.message : String(e)}`);
    return null;
  }
  const c = (typeof raw === 'object' && raw !== null ? raw : {}) as Record<string, unknown>;
  if (typeof c.baseUrl !== 'string' || !allowedBaseUrl(c.baseUrl) || typeof c.publicKey !== 'string' || c.publicKey === '') {
    log(`desktop app: updates are off: ${file} needs an https (or http://127.0.0.1) baseUrl and a publicKey`);
    return null;
  }
  const baseUrl = c.baseUrl.endsWith('/') ? c.baseUrl : `${c.baseUrl}/`;
  return { baseUrl, publicKey: c.publicKey, autoInstall: c.autoInstall === true };
}
