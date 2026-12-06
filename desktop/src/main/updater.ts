import { execFile, type ChildProcess } from 'node:child_process';
import { closeSync, mkdirSync, openSync, writeSync } from 'node:fs';
import { copyFile, mkdtemp, rm } from 'node:fs/promises';
import { join } from 'node:path';
import type { Manifest, PlatformKey, UpdateFile } from '../core-api.ts';
import { inApplications } from './location.ts';
import type { UpdateConfig } from './update-config.ts';
import { download, installerCommand, installerEnv, launchInstaller, type SpawnLike } from './update-install.ts';

export const FIRST_CHECK_MS = 30 * 1000;
export const LOOK_EVERY_MS = 10 * 60 * 1000;
export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
export const RETRY_AFTER_WAKE_MS = 5 * 60 * 1000;
export const MANIFEST_TIMEOUT_MS = 30 * 1000;
export const INSTALLER_TIMEOUT_MS = 10 * 60 * 1000;
export const DOWNLOAD_PREFIX = 'alweice-hub-update-';
/** The core's MANIFEST_MAX_BYTES; a longer answer is refused before it is all read */
export const MANIFEST_MAX_BYTES = 64 * 1024;
/** How long quitting waits for an unfinished download to stop before removing its folder */
export const STOP_WAIT_MS = 10 * 1000;
/** Reading the login item is a registry or file read that takes well under a second; longer means it hangs */
export const PORT_TIMEOUT_MS = 10 * 1000;
/** Unpacking the Linux tar.gz (about 100 MB) takes seconds; two minutes covers a slow disk */
export const UNPACK_TIMEOUT_MS = 2 * 60 * 1000;

/** installerRunning: Update was chosen while an installer that outlived its 10 minutes still runs */
export type FailReason = 'installerRunning';
export type UpdaterState =
  | { phase: 'idle' }
  | { phase: 'available' | 'downloading'; version: string }
  | { phase: 'failed'; version: string; log: string; reason?: FailReason };
export type UpdateEvent = { notify: 'available' | 'failed'; version: string };

type Timer = unknown;
export type Timers = {
  setTimeout(f: () => void, ms: number): Timer;
  clearTimeout(t: Timer): void;
  setInterval(f: () => void, ms: number): Timer;
  clearInterval(t: Timer): void;
};

export type FetchLike = (url: string, init: { signal: AbortSignal }) => Promise<Response>;

export type UpdaterCore = {
  readUpdateFile(): UpdateFile;
  writeUpdateFile(patch: Partial<UpdateFile>): UpdateFile;
  verifyManifest(text: string, publicKeyPem: string): Manifest | { error: string };
  platformKey(platform: NodeJS.Platform, arch: string): PlatformKey | null;
  isNewer(a: string, b: string): boolean;
  /** dirname of the core's log file */
  logDir: string;
};

export type UpdaterDeps = {
  config: UpdateConfig;
  appVersion: string;
  platform: NodeJS.Platform;
  arch: string;
  fetch: FetchLike;
  now: () => Date;
  timers: Timers;
  powerMonitor: { on(event: 'resume', f: () => void): unknown; off(event: 'resume', f: () => void): unknown };
  core: UpdaterCore;
  log: (text: string) => void;
  onChange: (state: UpdaterState, event?: UpdateEvent) => void;
  install: InstallDeps;
  /** The update that ended the last run and did not happen, from settleUpdate */
  failed?: { version: string; log: string } | null;
};

export type InstallDeps = {
  /** os.tmpdir(); downloads go into a fresh folder under it */
  tmpDir: string;
  env: NodeJS.ProcessEnv;
  /** The login item's --port; not this run's argv, so an update keeps what starts at login */
  loginItemPort(): Promise<number | null>;
  spawn?: SpawnLike;
  /** Unpacks the Linux tar.gz into dir */
  extract?: (file: string, dir: string, o: { env: NodeJS.ProcessEnv; signal: AbortSignal }) => Promise<void>;
  /** macOS: the running .app, the home folder, this process, swap.sh in the app's resources, and how the app quits */
  mac?: { appPath: string; home: string; pid: number; swapScript: string; quit: () => void };
};

export type Updater = {
  state(): UpdaterState;
  /** One check now; resolves true when the manifest was read and verified */
  check(): Promise<boolean>;
  /** Starts the update the menu, the window or a notification asked for */
  start(): void;
  /**
   * Stops the schedule and, before the installer has started, the download, whose folder it removes; resolves
   * once that is done. Once the installer runs, quitting is what it asked for and nothing is undone.
   */
  stop(): Promise<void>;
};

/** An unpackaged app never checks (anyone could point it anywhere); HUB_UPDATE_CHECK=off turns checks off */
export const updaterEnabled = (isPackaged: boolean, config: UpdateConfig | null, env: NodeJS.ProcessEnv): config is UpdateConfig =>
  isPackaged && config !== null && env.HUB_UPDATE_CHECK !== 'off';

/** The menu item and the window's button do something only in these phases */
export const acceptsUpdate = (s: UpdaterState): boolean => s.phase === 'available' || s.phase === 'failed';

export function requestUpdate(updater: Pick<Updater, 'state' | 'start'> | null): boolean {
  if (!updater || !acceptsUpdate(updater.state())) return false;
  updater.start();
  return true;
}

/** True when there was never an attempt, the last one is CHECK_EVERY_MS old, or the clock went back past it */
export function checkDue(attemptedAt: string | null | undefined, now: Date): boolean {
  const age = now.getTime() - (attemptedAt ? Date.parse(attemptedAt) : NaN);
  return Number.isNaN(age) || age >= CHECK_EVERY_MS || age < 0;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Rejects after ms through the injected timers, or when outer aborts, whatever the promise does with the signal */
export function withTimeout<T>(timers: Timers, ms: number, run: (signal: AbortSignal) => Promise<T>, what: string, outer?: AbortSignal): Promise<T> {
  const ac = new AbortController();
  let timer: Timer;
  let onAbort = () => {};
  const timedOut = new Promise<never>((_, reject) => {
    const stop = (e: Error) => {
      ac.abort(e);
      reject(e);
    };
    timer = timers.setTimeout(() => stop(new Error(`${what}: no answer within ${ms / 1000} s`)), ms);
    onAbort = () => stop(new Error('stopped'));
    if (outer?.aborted) onAbort();
    outer?.addEventListener('abort', onAbort, { once: true });
  });
  return Promise.race([run(ac.signal), timedOut]).finally(() => {
    timers.clearTimeout(timer);
    outer?.removeEventListener('abort', onAbort);
  });
}

/** The body as text, refused once it passes max bytes */
async function readLimited(res: Response, max: number, url: string): Promise<string> {
  if (!res.body) return '';
  const reader = res.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > max) {
      void reader.cancel();
      throw new Error(`${url} is larger than ${max} bytes`);
    }
    chunks.push(value);
  }
  return Buffer.concat(chunks).toString('utf8');
}

const untar = (file: string, dir: string, o: { env: NodeJS.ProcessEnv; signal: AbortSignal }): Promise<void> =>
  new Promise((resolve, reject) =>
    execFile('tar', ['-xzf', file, '-C', dir], { env: installerEnv(o.env), signal: o.signal }, (err, _out, stderr) =>
      err ? reject(new Error(`tar could not unpack ${file}: ${String(stderr).trim() || err.message}`)) : resolve(),
    ),
  );

type Job = { abort: AbortController; dir: string | null; pending: boolean; done: Promise<void> };

export function createUpdater(d: UpdaterDeps): Updater {
  const { core } = d;
  let state: UpdaterState = { phase: 'idle' };
  let stopped = false;
  let checking: Promise<boolean> | null = null;
  const timers: Timer[] = [];
  let interval: Timer | null = null;
  /** The update in progress, from the click until the installer ends or the app quits */
  let job: Job | null = null;
  /** An installer that outlived its 10 minutes; no second one starts while it runs */
  let lateInstaller: ChildProcess | null = null;

  const log = (text: string) => d.log(`desktop app: update: ${text}`);
  const save = (patch: Partial<UpdateFile>): void => {
    try {
      core.writeUpdateFile(patch);
    } catch (e) {
      log(`could not write update.json: ${message(e)}`);
    }
  };
  const set = (next: UpdaterState, event?: UpdateEvent) => {
    state = next;
    try {
      d.onChange(state, event);
    } catch (e) {
      log(`could not show the update state: ${message(e)}`);
    }
  };
  const after = (f: () => void, ms: number) => {
    const t = d.timers.setTimeout(() => {
      timers.splice(timers.indexOf(t), 1);
      if (!stopped) f();
    }, ms);
    timers.push(t);
  };

  /** The signed manifest for this machine, or an error naming the step that failed */
  async function fetchManifest(signal?: AbortSignal): Promise<Manifest> {
    if (!core.platformKey(d.platform, d.arch)) throw new Error(`there is no installer for ${d.platform}-${d.arch}`);
    const url = `${d.config.baseUrl}latest/download/update-manifest.json`;
    const text = await withTimeout(
      d.timers,
      MANIFEST_TIMEOUT_MS,
      async (signal) => {
        const res = await d.fetch(url, { signal });
        if (!res.ok) {
          void res.body?.cancel();
          throw new Error(`${url} answered ${res.status}`);
        }
        return readLimited(res, MANIFEST_MAX_BYTES, url);
      },
      url,
      signal,
    );
    const m = core.verifyManifest(text, d.config.publicKey);
    if ('error' in m) throw new Error(`refused the manifest: ${m.error}`);
    return m;
  }

  /** Whether the user has not been told about this version yet; an unreadable record counts as not told */
  const notYetNotified = (version: string, notified: string | null | undefined) =>
    !notified || core.isNewer(version, notified) || (notified !== version && !core.isNewer(notified, version));

  function found(version: string): void {
    const newer = core.isNewer(version, d.appVersion);
    if (state.phase === 'downloading') return;
    if (!newer) {
      if (state.phase === 'available' || state.phase === 'failed') set({ phase: 'idle' });
      return;
    }
    // A failure stays on screen until Update is chosen or the app restarts; the one exception is a version newer
    // than the one that failed, which replaces it like any newly found version
    if (state.phase === 'failed' && !core.isNewer(version, state.version)) return;
    const notify = notYetNotified(version, core.readUpdateFile().notified);
    // A version restored from update.json may never have been notified, if the app quit right after finding it
    if (state.phase === 'available' && state.version === version && !notify) return;
    if (notify) {
      save({ notified: version });
      set({ phase: 'available', version }, { notify: 'available', version });
    } else {
      set({ phase: 'available', version });
    }
  }

  async function runCheck(): Promise<boolean> {
    const at = d.now().toISOString();
    // Recorded first: the schedule goes by attempts, so an offline machine does not retry every 10 minutes
    save({ attemptedAt: at });
    try {
      const m = await fetchManifest();
      save({ attemptedAt: at, checkedAt: at, latest: m.version });
      if (!stopped) found(m.version);
      if (d.config.autoInstall && state.phase === 'available') start();
      return true;
    } catch (e) {
      log(`check failed: ${message(e)}`);
      return false;
    }
  }

  function check(): Promise<boolean> {
    if (stopped) return Promise.resolve(false);
    checking ??= runCheck().finally(() => (checking = null));
    return checking;
  }

  const lookDue = () => {
    if (checkDue(core.readUpdateFile().attemptedAt, d.now())) void check();
  };

  let wakeRetry = false;
  const onResume = () => {
    if (stopped || !checkDue(core.readUpdateFile().attemptedAt, d.now())) return;
    void check().then((ok) => {
      if (ok || wakeRetry) return;
      // One retry however often the machine wakes meanwhile
      wakeRetry = true;
      after(() => {
        wakeRetry = false;
        void check();
      }, RETRY_AFTER_WAKE_MS);
    });
  };

  const removeDir = async (dir: string | null) => {
    if (!dir) return;
    try {
      await rm(dir, { recursive: true, force: true });
    } catch (e) {
      // A running Setup keeps its file open on Windows; the next start removes the folder
      log(`could not remove ${dir}: ${message(e)}`);
    }
  };

  /** Ends the update as failed: the window and menu offer Update again, and a notification says so */
  async function fail(version: string, why: string): Promise<void> {
    const j = job;
    job = null;
    log(`update to ${version} failed: ${why}`);
    if (j?.pending) save({ pending: null });
    save({ failed: { log: core.logDir } });
    set({ phase: 'failed', version, log: core.logDir }, { notify: 'failed', version });
    // An installer still running from the folder needs it; a later start removes it once it is an hour old
    if (!lateInstaller) await removeDir(j?.dir ?? null);
  }

  async function update(j: Job, version: string): Promise<void> {
    const m = await fetchManifest(j.abort.signal);
    if (!core.isNewer(m.version, d.appVersion)) throw new Error(`${m.version} is not newer than ${d.appVersion}`);
    if (m.version !== version && !stopped) set({ phase: 'downloading', version: m.version });
    const f = m.files[core.platformKey(d.platform, d.arch)!];
    const mac = d.platform === 'darwin' ? d.install.mac : undefined;
    if (d.platform === 'darwin') {
      if (!mac) throw new Error('macOS needs the app path');
      // Only the copy in an Applications folder is replaced, never a copy run from somewhere else
      if (!inApplications(mac.appPath, mac.home)) throw new Error(`${mac.appPath} is not in /Applications or ~/Applications`);
    }
    j.dir = await mkdtemp(join(d.install.tmpDir, DOWNLOAD_PREFIX));
    if (stopped) throw new Error('stopped');
    const file = join(j.dir, f.name);
    const got = await download(`${d.config.baseUrl}download/v${m.version}/${f.name}`, file, {
      fetch: d.fetch,
      timers: d.timers,
      maxBytes: f.size,
      signal: j.abort.signal,
    });
    if (got.size !== f.size || got.sha256 !== f.sha256) {
      throw new Error(`${f.name} is ${got.size} bytes with SHA-256 ${got.sha256}; the manifest says ${f.size} bytes and ${f.sha256}`);
    }
    let port: number | null;
    try {
      port = await withTimeout(d.timers, PORT_TIMEOUT_MS, () => d.install.loginItemPort(), 'reading the login item', j.abort.signal);
    } catch (e) {
      // Without it the installer would write the login item again without its --port
      throw new Error(`could not read the login item's port: ${message(e)}`);
    }
    if (d.platform === 'linux') {
      const dir = j.dir;
      const extract = d.install.extract ?? untar;
      await withTimeout(d.timers, UNPACK_TIMEOUT_MS, (signal) => extract(file, dir, { env: d.install.env, signal }), `unpacking ${f.name}`, j.abort.signal);
    }
    let swapScript: string | undefined;
    if (mac) {
      // A copy: swap.sh replaces the app it ships in
      swapScript = join(j.dir, 'swap.sh');
      await copyFile(mac.swapScript, swapScript);
    }
    const cmd = installerCommand(d.platform, { file, dir: j.dir, port, logDir: core.logDir, swapScript, appPath: mac?.appPath, pid: mac?.pid });
    if (stopped) throw new Error('stopped');

    mkdirSync(core.logDir, { recursive: true });
    const fd = openSync(join(core.logDir, 'update.log'), 'a');
    let child: ChildProcess;
    try {
      // Right before the installer starts, never after: the app it starts next reads this to tell how it went
      core.writeUpdateFile({ pending: { version: m.version, download: j.dir, startedAt: d.now().toISOString() } });
      j.pending = true;
      const line = `starting ${cmd.command} ${cmd.args.join(' ')}`;
      log(line);
      // Setup prints nothing; the line says when and what ran
      writeSync(fd, `${d.now().toISOString()} ${line}\n`);
      child = launchInstaller(cmd, { spawn: d.install.spawn, env: d.install.env, logFd: fd });
    } finally {
      closeSync(fd);
    }
    // Setup and install.sh quit this app through alweice-hub stop, so while it still runs the installer has not finished
    const ended = (why: string) => {
      if (!stopped && job === j) void fail(m.version, why);
    };
    child.on('error', (e) => ended(`could not start the installer: ${e.message}`));
    child.on('exit', (code, signal) => {
      if (lateInstaller === child) {
        lateInstaller = null;
        // "Still running" is no longer true; Update can try again
        if (state.phase === 'failed' && state.reason === 'installerRunning') set({ phase: 'failed', version: state.version, log: state.log });
      }
      ended(code === 0 ? 'the installer ended without quitting the app' : `the installer ended with ${code ?? signal}`);
    });
    after(() => {
      if (stopped || job !== j) return;
      // Left running: it may still be waiting for the person, and two installers must never run at once
      if (child.exitCode === null && child.signalCode === null) lateInstaller = child;
      ended(`the installer did not quit the app within ${INSTALLER_TIMEOUT_MS / 60000} minutes`);
    }, INSTALLER_TIMEOUT_MS);
    // swap.sh waits for this process to end before it replaces the app; spawn reports a failure to start later, as 'error'
    if (mac) child.once('spawn', () => mac.quit());
  }

  function start(): void {
    if (stopped || job || !acceptsUpdate(state) || state.phase === 'idle') return;
    if (lateInstaller) {
      log('the last installer still runs; not starting another');
      set({ phase: 'failed', version: state.version, log: core.logDir, reason: 'installerRunning' }, { notify: 'failed', version: state.version });
      return;
    }
    const version = state.version;
    save({ failed: null });
    set({ phase: 'downloading', version });
    const j: Job = { abort: new AbortController(), dir: null, pending: false, done: Promise.resolve() };
    job = j;
    j.done = update(j, version).catch(async (e) => {
      if (stopped) {
        if (!j.pending) await removeDir(j.dir);
        return;
      }
      await fail(state.phase === 'downloading' ? state.version : version, message(e));
    });
  }

  // Restore what the last check found, so the menu has the item before the first check of this run
  const latest = core.readUpdateFile().latest;
  if (latest && core.isNewer(latest, d.appVersion)) state = { phase: 'available', version: latest };
  if (d.failed && core.isNewer(d.failed.version, d.appVersion)) state = { phase: 'failed', version: d.failed.version, log: d.failed.log };

  after(() => {
    void check();
    if (!stopped) interval = d.timers.setInterval(lookDue, LOOK_EVERY_MS);
  }, FIRST_CHECK_MS);
  d.powerMonitor.on('resume', onResume);

  return {
    state: () => state,
    check,
    start,
    async stop() {
      if (stopped) return;
      stopped = true;
      for (const t of timers.splice(0)) d.timers.clearTimeout(t);
      if (interval !== null) d.timers.clearInterval(interval);
      d.powerMonitor.off('resume', onResume);
      const j = job;
      if (!j || j.pending) return;
      j.abort.abort();
      // Creating the folder and copying swap.sh do not stop on the signal; quitting does not wait for them long
      let timer: Timer;
      await Promise.race([j.done, new Promise<void>((r) => (timer = d.timers.setTimeout(r, STOP_WAIT_MS)))]);
      d.timers.clearTimeout(timer!);
      await removeDir(j.dir);
    },
  };
}
