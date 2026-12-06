import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { dataDir } from './config.ts';

/** The last update check and the desktop updater's state; every field may be missing */
export type UpdateFile = {
  attemptedAt?: string | null;
  checkedAt?: string | null;
  latest?: string | null;
  notified?: string | null;
  pending?: { version: string; download: string; startedAt: string } | null;
  failed?: { log: string } | null;
};

export const updateFilePath = (): string => join(dataDir(), 'update.json');

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const str = (v: unknown): v is string => typeof v === 'string';

/** Keeps only the fields with the right type; anything else counts as missing */
function clean(v: unknown): UpdateFile {
  if (!isObject(v)) return {};
  const out: UpdateFile = {};
  for (const key of ['attemptedAt', 'checkedAt', 'latest', 'notified'] as const) {
    if (v[key] === null || str(v[key])) out[key] = v[key];
  }
  const p = v.pending;
  if (p === null || (isObject(p) && str(p.version) && str(p.download) && str(p.startedAt))) {
    out.pending = p === null ? null : { version: p.version as string, download: p.download as string, startedAt: p.startedAt as string };
  }
  const f = v.failed;
  if (f === null || (isObject(f) && str(f.log))) out.failed = f === null ? null : { log: f.log as string };
  return out;
}

/** {} when there is no file or it can't be read */
export function readUpdateFile(): UpdateFile {
  try {
    return clean(JSON.parse(readFileSync(updateFilePath(), 'utf8')));
  } catch {
    return {};
  }
}

/** Like readUpdateFile, but throws when the file exists and can't be read, so a write never drops its fields */
function currentForWrite(): UpdateFile {
  let text: string;
  try {
    text = readFileSync(updateFilePath(), 'utf8');
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === 'ENOENT') return {};
    throw e;
  }
  try {
    return clean(JSON.parse(text));
  } catch {
    return {};
  }
}

/** Merges the patch into the current file and replaces it in one rename; throws when the write fails */
export function writeUpdateFile(patch: Partial<UpdateFile>): UpdateFile {
  const next = clean({ ...currentForWrite(), ...patch });
  const file = updateFilePath();
  // Same folder as the target: a rename across drives fails on Windows
  const tmp = `${file}.${process.pid}.tmp`;
  mkdirSync(dataDir(), { recursive: true });
  writeFileSync(tmp, JSON.stringify(next));
  try {
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
  return next;
}
