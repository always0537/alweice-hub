import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { dataDir } from './config.ts';

/** Written by the desktop app: where it is installed, its process while it runs, and its core's port */
export type DesktopFile = { app: string; pid: number | null; startedAt: string | null; port: number | null; windowOpen: boolean };

export const desktopFilePath = (): string => join(dataDir(), 'desktop.json');

const intOrNull = (v: unknown) => v === null || Number.isInteger(v);

export function isDesktopFile(v: unknown): v is DesktopFile {
  if (typeof v !== 'object' || v === null) return false;
  const o = v as Record<string, unknown>;
  return (
    typeof o.app === 'string' &&
    o.app !== '' &&
    intOrNull(o.pid) &&
    (o.startedAt === null || typeof o.startedAt === 'string') &&
    intOrNull(o.port) &&
    typeof o.windowOpen === 'boolean'
  );
}

/** Null when there is no file or it is not one this version understands */
export function readDesktopFile(): DesktopFile | null {
  try {
    const data: unknown = JSON.parse(readFileSync(desktopFilePath(), 'utf8'));
    return isDesktopFile(data) ? data : null;
  } catch {
    return null;
  }
}

/** Merges the patch into the current file (or the defaults) and replaces it in one rename */
export function writeDesktopFile(patch: Partial<DesktopFile>): DesktopFile {
  const current = readDesktopFile() ?? { app: '', pid: null, startedAt: null, port: null, windowOpen: false };
  const next: DesktopFile = { ...current, ...patch };
  if (!isDesktopFile(next)) throw new Error('desktop.json needs the app path');
  const file = desktopFilePath();
  const tmp = `${file}.${process.pid}.tmp`;
  mkdirSync(dataDir(), { recursive: true });
  writeFileSync(tmp, JSON.stringify(next));
  renameSync(tmp, file);
  return next;
}

export function removeDesktopFile(): void {
  rmSync(desktopFilePath(), { force: true });
}
