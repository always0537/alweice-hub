import { existsSync } from 'node:fs';
import { desktopFilePath, readDesktopFile, removeDesktopFile } from './desktop-file.ts';

export type Route = 'desktop' | 'npm-refuse' | 'core';

export const REFUSAL = `This machine has the Alweice Hub desktop app. Only one kind can be installed.
- To keep the desktop app: npm uninstall -g @alweice0537/alweice-hub
  (the desktop app has its own alweice-hub command)
- To use this npm version instead: uninstall the desktop app first`;

/** Which copy of the CLI this is: the desktop app's, the npm package's on a machine with the desktop app, or a plain core */
export function route(rt: { electron: boolean }): Route {
  if (rt.electron) return 'desktop';
  const desktop = readDesktopFile();
  if (desktop === null) return 'core';
  // Only checked for existence, never run
  if (existsSync(desktop.app)) return 'npm-refuse';
  try {
    removeDesktopFile();
  } catch {
    // Still a plain core; the next run tries again
  }
  console.error(`The desktop app recorded in ${desktopFilePath()} is gone; using this npm copy.`);
  return 'core';
}
