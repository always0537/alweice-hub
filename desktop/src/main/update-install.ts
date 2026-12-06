import { spawn as nodeSpawn, type ChildProcess } from 'node:child_process';
import { createHash } from 'node:crypto';
import { open } from 'node:fs/promises';
import { basename, join } from 'node:path';
import type { FetchLike, Timers } from './updater.ts';

export const IDLE_MS = 60 * 1000;

/**
 * Streams url into file (created, never overwritten) and hashes it on the way; fails when no data comes for
 * idleMs, when it grows past maxBytes, or when signal aborts.
 */
export async function download(
  url: string,
  file: string,
  o: { fetch: FetchLike; timers: Timers; idleMs?: number; maxBytes: number; signal?: AbortSignal },
): Promise<{ sha256: string; size: number }> {
  const idleMs = o.idleMs ?? IDLE_MS;
  // First: nothing below is set up when the file can't be created
  const out = await open(file, 'wx', 0o600);
  const ac = new AbortController();
  let fail: (e: Error) => void = () => {};
  const failed = new Promise<never>((_, reject) => (fail = reject));
  // Keeps the race from reporting an unhandled rejection when the download ends first
  failed.catch(() => {});
  const stop = (e: Error) => {
    ac.abort(e);
    fail(e);
  };
  const onAbort = () => stop(new Error('the download was stopped'));
  if (o.signal?.aborted) onAbort();
  o.signal?.addEventListener('abort', onAbort, { once: true });
  let idle: unknown = null;
  const touch = () => {
    if (idle !== null) o.timers.clearTimeout(idle);
    idle = o.timers.setTimeout(() => stop(new Error(`no data for ${idleMs / 1000} s from ${url}`)), idleMs);
  };

  try {
    touch();
    const res = await Promise.race([o.fetch(url, { signal: ac.signal }), failed]);
    if (!res.ok || !res.body) throw new Error(`${url} answered ${res.status}`);
    const reader = res.body.getReader();
    const hash = createHash('sha256');
    let size = 0;
    for (;;) {
      touch();
      const { done, value } = await Promise.race([reader.read(), failed]);
      if (done) break;
      size += value.byteLength;
      if (size > o.maxBytes) throw new Error(`${url} is larger than the ${o.maxBytes} bytes the manifest gives`);
      hash.update(value);
      // One write can take fewer bytes than given, for example on a nearly full disk
      for (let done = 0; done < value.byteLength; ) done += (await out.write(value, done)).bytesWritten;
    }
    return { sha256: hash.digest('hex'), size };
  } catch (e) {
    ac.abort();
    throw e;
  } finally {
    if (idle !== null) o.timers.clearTimeout(idle);
    o.signal?.removeEventListener('abort', onAbort);
    await out.close();
  }
}

export type InstallerOptions = {
  /** The downloaded installer: Setup, the tar.gz or the dmg */
  file: string;
  /** The folder it was downloaded into */
  dir: string;
  /** The login item's --port, passed on so the installer writes it again */
  port: number | null;
  logDir: string;
  /** macOS only: swap.sh copied into dir, the .app to replace and this process */
  swapScript?: string;
  appPath?: string;
  pid?: number;
};

/** The program and arguments that install the downloaded file */
export function installerCommand(platform: NodeJS.Platform, o: InstallerOptions): { command: string; args: string[] } {
  if (platform === 'win32') {
    // One array element per argument: spawn quotes a /LOG= value with spaces as a whole, which Setup reads back
    const args = ['/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', `/LOG=${join(o.logDir, 'update-setup.log')}`];
    if (o.port !== null) args.push(`/PORT=${o.port}`);
    return { command: o.file, args };
  }
  const portArgs = o.port !== null ? ['--port', String(o.port)] : [];
  if (platform === 'darwin') {
    if (!o.swapScript || !o.appPath || o.pid === undefined) throw new Error('macOS needs swap.sh, the app and the pid');
    return { command: '/bin/sh', args: [o.swapScript, o.appPath, o.file, String(o.pid), ...portArgs] };
  }
  return { command: '/bin/sh', args: [join(o.dir, tarFolder(o.file), 'install.sh'), ...portArgs] };
}

/** The top folder of the Linux tar.gz: its name without .tar.gz */
export const tarFolder = (file: string): string => basename(file).replace(/\.tar\.gz$/, '');

/** Without the variables that would make Electron run as Node or the launcher think it was started by itself */
export function installerEnv(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const out = { ...env };
  delete out.ELECTRON_RUN_AS_NODE;
  delete out.ALWEICE_HUB_LAUNCHER;
  return out;
}

export type SpawnLike = (command: string, args: string[], options: Parameters<typeof nodeSpawn>[2]) => ChildProcess;

/**
 * Starts the installer so it outlives this app (see docs/decisions.md). Run straight from the file net.fetch
 * wrote, never through shell.openPath or open(1): nothing marks it as downloaded, so SmartScreen and Gatekeeper
 * do not stop it.
 */
export function launchInstaller(
  cmd: { command: string; args: string[] },
  o: { spawn?: SpawnLike; env: NodeJS.ProcessEnv; logFd: number | 'ignore' },
): ChildProcess {
  const child = (o.spawn ?? nodeSpawn)(cmd.command, cmd.args, {
    detached: true,
    stdio: ['ignore', o.logFd, o.logFd],
    env: installerEnv(o.env),
    // Setup's /SILENT shows its progress window
    windowsHide: false,
  });
  child.unref();
  return child;
}
