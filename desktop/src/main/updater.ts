import type { Manifest, PlatformKey, UpdateFile } from '../core-api.ts';
import type { UpdateConfig } from './update-config.ts';

export const FIRST_CHECK_MS = 30 * 1000;
export const LOOK_EVERY_MS = 10 * 60 * 1000;
export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
export const RETRY_AFTER_WAKE_MS = 5 * 60 * 1000;
export const MANIFEST_TIMEOUT_MS = 30 * 1000;

export type UpdaterState = { phase: 'idle' } | { phase: 'available' | 'downloading' | 'failed'; version: string; log?: string };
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
};

export type Updater = {
  state(): UpdaterState;
  /** One check now; resolves true when the manifest was read and verified */
  check(): Promise<boolean>;
  /** Starts the update the menu, the window or a notification asked for */
  start(): void;
  /** Stops the schedule */
  stop(): void;
};

/** An unpackaged app never checks (anyone could point it anywhere); HUB_UPDATE_CHECK=off turns checks off */
export const updaterEnabled = (isPackaged: boolean, config: UpdateConfig | null, env: NodeJS.ProcessEnv): config is UpdateConfig =>
  isPackaged && config !== null && env.HUB_UPDATE_CHECK !== 'off';

/** The menu item and the window's button do something only in these phases */
export const acceptsUpdate = (s: UpdaterState): boolean => s.phase === 'available' || s.phase === 'failed';

/** What hub:update and the menu item do */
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

/** Rejects after ms through the injected timers, whatever the promise does with the signal */
export function withTimeout<T>(timers: Timers, ms: number, run: (signal: AbortSignal) => Promise<T>, what: string): Promise<T> {
  const ac = new AbortController();
  let timer: Timer;
  const timedOut = new Promise<never>((_, reject) => {
    timer = timers.setTimeout(() => {
      const e = new Error(`${what}: no answer within ${ms / 1000} s`);
      ac.abort(e);
      reject(e);
    }, ms);
  });
  return Promise.race([run(ac.signal), timedOut]).finally(() => timers.clearTimeout(timer));
}

export function createUpdater(d: UpdaterDeps): Updater {
  const { core } = d;
  let state: UpdaterState = { phase: 'idle' };
  let stopped = false;
  let checking: Promise<boolean> | null = null;
  const timers: Timer[] = [];
  let interval: Timer | null = null;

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
    d.onChange(state, event);
  };
  const after = (f: () => void, ms: number) => {
    const t = d.timers.setTimeout(() => {
      timers.splice(timers.indexOf(t), 1);
      if (!stopped) f();
    }, ms);
    timers.push(t);
  };

  /** The signed manifest for this machine, or an error naming the step that failed */
  async function fetchManifest(): Promise<Manifest> {
    if (!core.platformKey(d.platform, d.arch)) throw new Error(`there is no installer for ${d.platform}-${d.arch}`);
    const url = `${d.config.baseUrl}latest/download/update-manifest.json`;
    const text = await withTimeout(
      d.timers,
      MANIFEST_TIMEOUT_MS,
      async (signal) => {
        const res = await d.fetch(url, { signal });
        if (!res.ok) throw new Error(`${url} answered ${res.status}`);
        return res.text();
      },
      url,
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
    // An update in progress keeps its phase; the window and the menu show it until it ends
    if (state.phase === 'downloading') return;
    if (!newer) {
      if (state.phase !== 'idle') set({ phase: 'idle' });
      return;
    }
    // A failed update stays on screen until Update is chosen again or the app restarts
    if ((state.phase === 'available' || state.phase === 'failed') && state.version === version) return;
    if (notYetNotified(version, core.readUpdateFile().notified)) {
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

  const onResume = () => {
    if (stopped || !checkDue(core.readUpdateFile().attemptedAt, d.now())) return;
    void check().then((ok) => {
      if (!ok) after(() => void check(), RETRY_AFTER_WAKE_MS);
    });
  };

  // Restore what the last check found, so the menu has the item before the first check of this run
  const latest = core.readUpdateFile().latest;
  if (latest && core.isNewer(latest, d.appVersion)) state = { phase: 'available', version: latest };

  after(() => {
    void check();
    if (!stopped) interval = d.timers.setInterval(lookDue, LOOK_EVERY_MS);
  }, FIRST_CHECK_MS);
  d.powerMonitor.on('resume', onResume);

  return {
    state: () => state,
    check,
    start() {
      if (stopped || !acceptsUpdate(state)) return;
      log(`no installer step yet for ${'version' in state ? state.version : ''}`);
    },
    stop() {
      if (stopped) return;
      stopped = true;
      for (const t of timers.splice(0)) d.timers.clearTimeout(t);
      if (interval !== null) d.timers.clearInterval(interval);
      d.powerMonitor.off('resume', onResume);
    },
  };
}
