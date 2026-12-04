import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { dataDir } from './config.ts';

export type CoreFile = { pid: number; port: number; startedAt: string };

export const coreFilePath = (): string => join(dataDir(), 'core.json');

/** When this process started, as the OS would report it; not when the file is written */
export const processStartedAt = (): string => new Date(Date.now() - process.uptime() * 1000).toISOString();

export function isCoreFile(v: unknown): v is CoreFile {
  if (typeof v !== 'object' || v === null) return false;
  const o = v as Record<string, unknown>;
  return Number.isInteger(o.pid) && (o.pid as number) > 0 && Number.isInteger(o.port) && typeof o.startedAt === 'string' && !Number.isNaN(Date.parse(o.startedAt));
}

/** Writes a temporary file and renames it over core.json; false when that fails */
export function writeCoreFile(data: CoreFile): boolean {
  const file = coreFilePath();
  const tmp = `${file}.${process.pid}.tmp`;
  try {
    mkdirSync(dataDir(), { recursive: true });
    writeFileSync(tmp, JSON.stringify(data));
    renameSync(tmp, file);
    return true;
  } catch {
    try {
      rmSync(tmp, { force: true });
    } catch {
      // Nothing more to do; the caller only logs
    }
    return false;
  }
}

export function readCoreFile(): CoreFile | null {
  try {
    const data: unknown = JSON.parse(readFileSync(coreFilePath(), 'utf8'));
    return isCoreFile(data) ? data : null;
  } catch {
    return null;
  }
}

/** Removes core.json only when it names this pid, so a newer core's file stays */
export function removeCoreFileIfMine(pid: number): void {
  if (readCoreFile()?.pid !== pid) return;
  try {
    rmSync(coreFilePath(), { force: true });
  } catch {
    // Another process may be replacing it
  }
}
