/** How the app watches its core: when to restart it, when to force it, and when to report that it keeps failing */

export const PROBE_MS = 5000;
export const MAX_MISSES = 3;
/** A core that has not answered yet is still starting for this long; its missed probes count only after that */
export const STARTUP_MS = 15000;
const FIRST_DELAY_MS = 1000;
const MAX_DELAY_MS = 30000;
/** A core that answered and lived this long was healthy; the next failure starts the backoff over */
export const HEALTHY_MS = 60000;
/** Exits in a row without ever answering before the window reports startFailed */
export const START_FAILED_AFTER = 3;

/** The wait before the next start after `failures` failures in a row (1 or more): 1, 2, 4, 8… seconds, at most 30 */
export const nextDelay = (failures: number): number => Math.min(MAX_DELAY_MS, FIRST_DELAY_MS * 2 ** Math.max(0, failures - 1));

/** A core that is alive but missed this many probes in a row is hung */
export const shouldKill = (misses: number): boolean => misses >= MAX_MISSES;

export type ProbeState = { state: 'running'; pid: number } | { state: 'stopped' } | { state: 'foreign' };

/** A core that answers on the port but is not the app's own process counts as another program */
export function ownProbe<P extends ProbeState>(probe: P, childPid: number | undefined): P | { state: 'foreign' } {
  return probe.state === 'running' && probe.pid !== childPid ? { state: 'foreign' } : probe;
}

/** Splits output into whole lines; the unfinished end waits for the next chunk */
export function takeLines(pending: string, chunk: string): { lines: string; pending: string } {
  const text = pending + chunk;
  const end = text.lastIndexOf('\n');
  return end < 0 ? { lines: '', pending: text } : { lines: text.slice(0, end + 1), pending: text.slice(end + 1) };
}

export type Health = {
  /** Failures in a row, for the backoff */
  failures: number;
  /** Exits in a row of cores that never answered */
  silentExits: number;
  startFailed: boolean;
  /** Probes in a row the current core did not answer */
  misses: number;
  /** The current core answered at least once */
  answered: boolean;
  /** When the current core was started */
  startedAt: number;
};

export const initialHealth = (): Health => ({ failures: 0, silentExits: 0, startFailed: false, misses: 0, answered: false, startedAt: 0 });

export const onStarted = (h: Health, now: number): Health => ({ ...h, misses: 0, answered: false, startedAt: now });

export function onProbe(h: Health, running: boolean, now: number): Health {
  if (running) return { ...h, misses: 0, answered: true, silentExits: 0, startFailed: false };
  if (!h.answered && now - h.startedAt < STARTUP_MS) return h;
  return { ...h, misses: h.misses + 1 };
}

/** The core ended (or was killed) without the app asking it to; returns the new health and the wait before the next start */
export function onExit(h: Health, now: number): { health: Health; delay: number } {
  const healthy = h.answered && now - h.startedAt >= HEALTHY_MS;
  const failures = healthy ? 1 : h.failures + 1;
  const silentExits = h.answered ? 0 : h.silentExits + 1;
  const startFailed = h.startFailed || silentExits >= START_FAILED_AFTER;
  return { health: { ...h, failures, silentExits, startFailed, misses: 0 }, delay: nextDelay(failures) };
}

/**
 * Ending a hung core: on Windows ChildProcess.kill() is TerminateProcess; elsewhere it sends SIGTERM, which a
 * core whose event loop is stuck never handles, so SIGKILL goes to the pid instead.
 */
export function killMethod(platform: NodeJS.Platform, pid: number | undefined): 'terminate' | 'sigkill' | 'none' {
  if (platform === 'win32') return 'terminate';
  // Without a pid the core has not started yet or has already ended; ChildProcess.kill() would only send SIGTERM
  return pid === undefined ? 'none' : 'sigkill';
}

export type TestHooks = {
  /** Forked instead of the core's desktop-core.js */
  coreEntry: string | null;
  /** The core is not told the app's pid, so it does not end with the app */
  noParentPid: boolean;
  /** Replaces the default port 7800, so tests never touch the user's core */
  defaultPort: number | null;
  /** Shows the drag prototype under the status page */
  dragPrototype: boolean;
};

/** Settings for the lifecycle tests; a packaged app ignores them all */
export function testHooks(isPackaged: boolean, env: NodeJS.ProcessEnv): TestHooks {
  if (isPackaged) return { coreEntry: null, noParentPid: false, defaultPort: null, dragPrototype: false };
  const raw = env.ALWEICE_HUB_TEST_DEFAULT_PORT ?? '';
  const port = /^\d+$/.test(raw) && Number(raw) >= 1 && Number(raw) <= 65535 ? Number(raw) : null;
  return { coreEntry: env.ALWEICE_HUB_TEST_CORE_ENTRY || null, noParentPid: env.ALWEICE_HUB_TEST_NO_PARENT_PID === '1', defaultPort: port, dragPrototype: env.ALWEICE_HUB_DRAG_PROTOTYPE === '1' };
}

/** The environment of the core process */
export function coreEnv(base: NodeJS.ProcessEnv, port: number, parentPid: number | null): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...base, ALWEICE_HUB_PORT: String(port) };
  delete env.ELECTRON_RUN_AS_NODE;
  delete env.ALWEICE_HUB_LAUNCHER;
  delete env.ALWEICE_HUB_PARENT_PID;
  if (parentPid !== null) env.ALWEICE_HUB_PARENT_PID = String(parentPid);
  return env;
}
