import { lstat, readdir, rm } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import type { UpdateFile } from '../core-api.ts';
import { DOWNLOAD_PREFIX } from './updater.ts';

export const PENDING_MAX_AGE_MS = 60 * 60 * 1000;
export const LEFTOVER_AGE_MS = 60 * 60 * 1000;
export const REMOVE_RETRY_MS = 60 * 1000;

export type SettleDeps = {
  appVersion: string;
  platform: NodeJS.Platform;
  now: () => Date;
  core: { readUpdateFile(): UpdateFile; writeUpdateFile(patch: Partial<UpdateFile>): UpdateFile; logDir: string };
  /** os.tmpdir() */
  tmpDir: string;
  /** process.getuid(); only folders of this user are removed on macOS and Linux */
  uid: number | null;
  /** macOS: the running .app, next to which swap.sh may have left .<name>.old */
  appPath?: string;
  setTimeout: (f: () => void, ms: number) => unknown;
  log: (text: string) => void;
  fs?: { rm: typeof rm; readdir: typeof readdir; lstat: typeof lstat };
};

/** A download folder the updater made: directly in tmpDir and named alweice-hub-update-* */
export function isDownloadDir(path: string, tmpDir: string, platform: NodeJS.Platform): boolean {
  const p = resolve(path);
  const parent = dirname(p);
  const same = platform === 'win32' ? parent.toLowerCase() === resolve(tmpDir).toLowerCase() : parent === resolve(tmpDir);
  return same && basename(p).startsWith(DOWNLOAD_PREFIX) && basename(p).length > DOWNLOAD_PREFIX.length;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/**
 * Runs at every start of the packaged app, before the tray: tells from pending whether the update that ended the
 * last run worked, drops the last run's failure, and removes what updates left behind. Returns the failure to show.
 */
export function settleUpdate(d: SettleDeps): { failed: { version: string; log: string } | null } {
  const fs = d.fs ?? { rm, readdir, lstat };
  const log = (text: string) => d.log(`desktop app: update: ${text}`);
  const file = d.core.readUpdateFile();
  const patch: Partial<UpdateFile> = {};
  let failed: { version: string; log: string } | null = null;

  // A failure stays on screen for the run that found it and goes at the next start
  if (file.failed) patch.failed = null;
  const p = file.pending;
  if (p) {
    patch.pending = null;
    const age = d.now().getTime() - Date.parse(p.startedAt);
    if (!(age >= 0 && age <= PENDING_MAX_AGE_MS)) {
      log(`dropping the record of the update to ${p.version} started at ${p.startedAt}`);
    } else if (p.version === d.appVersion) {
      log(`updated to ${p.version}`);
    } else {
      log(`the update to ${p.version} did not happen; this is ${d.appVersion}`);
      failed = { version: p.version, log: d.core.logDir };
      patch.failed = { log: d.core.logDir };
    }
  }
  if (Object.keys(patch).length > 0) {
    try {
      d.core.writeUpdateFile(patch);
    } catch (e) {
      log(`could not write update.json: ${message(e)}`);
    }
  }

  const remove = async (dir: string, retry: boolean): Promise<void> => {
    try {
      await fs.rm(dir, { recursive: true, force: true });
    } catch (e) {
      // Measured on Windows: the Setup that started this app can still hold its file for a moment
      if (retry) d.setTimeout(() => void remove(dir, false), REMOVE_RETRY_MS);
      else log(`could not remove ${dir}: ${message(e)}`);
    }
  };

  if (p) {
    if (isDownloadDir(p.download, d.tmpDir, d.platform)) void remove(p.download, true);
    else log(`not removing ${p.download}: it is not an update download folder`);
  }
  void (async () => {
    let names: string[];
    try {
      names = await fs.readdir(d.tmpDir);
    } catch {
      return;
    }
    for (const name of names) {
      const dir = join(d.tmpDir, name);
      if (!name.startsWith(DOWNLOAD_PREFIX) || (p && resolve(dir) === resolve(p.download))) continue;
      try {
        const st = await fs.lstat(dir);
        // %TEMP% on Windows belongs to one user; /tmp elsewhere is shared
        const mine = d.platform === 'win32' || st.uid === d.uid;
        if (st.isDirectory() && mine && d.now().getTime() - st.mtimeMs > LEFTOVER_AGE_MS) await remove(dir, false);
      } catch {
        // Gone already, or not ours to read
      }
    }
  })();
  if (d.platform === 'darwin' && d.appPath) {
    void remove(join(dirname(d.appPath), `.${basename(d.appPath)}.old`), false);
  }
  return { failed };
}
