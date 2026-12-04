import { posix, win32 } from 'node:path';

/** The alweice-hub launcher inside an installed app */
export function launcherPath(platform: NodeJS.Platform, execPath: string, resourcesPath: string): string {
  if (platform === 'win32') return win32.join(win32.dirname(execPath), 'bin', 'alweice-hub.cmd');
  if (platform === 'darwin') return posix.join(resourcesPath, 'bin', 'alweice-hub');
  return posix.join(posix.dirname(execPath), 'bin', 'alweice-hub');
}

/** X.app/Contents/MacOS/<exe> → X.app */
export const appBundlePath = (exe: string): string => posix.dirname(posix.dirname(posix.dirname(exe)));

/** True when the .app sits directly in /Applications or ~/Applications */
export function inApplications(appPath: string, home: string): boolean {
  const parent = posix.dirname(posix.normalize(appPath).replace(/\/+$/, ''));
  return parent === '/Applications' || parent === posix.join(home, 'Applications');
}

/** `--port <n>` anywhere in argv, or the default */
export function portArg(argv: readonly string[], defaultPort = 7800): number {
  const i = argv.indexOf('--port');
  if (i < 0) return defaultPort;
  const raw = argv[i + 1] ?? '';
  const n = /^\d+$/.test(raw) ? Number(raw) : 0;
  if (n < 1 || n > 65535) throw new Error(`--port needs a number from 1 to 65535, not ${raw}`);
  return n;
}
