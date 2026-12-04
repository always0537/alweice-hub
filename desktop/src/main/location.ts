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

