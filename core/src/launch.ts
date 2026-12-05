import { fileURLToPath } from 'node:url';
import type { Launch } from './service/types.ts';

// Both src/ and dist/ sit directly under the package root
export const BIN = fileURLToPath(new URL('../bin/alweice-hub.js', import.meta.url));

/** The desktop app's login item starts it with this (service/desktop-login-item.ts) */
export const BACKGROUND_FLAG = '--background';

export type Runtime = { platform: NodeJS.Platform; execPath: string; electron: boolean };
export const thisRuntime = (): Runtime => ({ platform: process.platform, execPath: process.execPath, electron: Boolean(process.versions.electron) });

/** How a login item starts this copy of the core: this Node and this package's bin */
export function selfLaunch(env: NodeJS.ProcessEnv = process.env, rt: Runtime = thisRuntime()): Launch {
  return {
    argv: [rt.execPath, BIN],
    env: env.HUB_DATA_DIR ? { HUB_DATA_DIR: env.HUB_DATA_DIR } : {},
    path: env.PATH ?? '',
  };
}

export function sameLaunch(a: readonly string[] | null, b: readonly string[], platform: NodeJS.Platform = process.platform): boolean {
  if (!a || a.length !== b.length) return false;
  const norm = platform === 'win32' ? (s: string) => s.toLowerCase() : (s: string) => s;
  return a.every((x, i) => norm(x) === norm(b[i]!));
}
