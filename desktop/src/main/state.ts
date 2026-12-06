import type { Probe } from '../core-api.ts';
import type { HubState, Kind, UpdateView } from '../hub-state.ts';

/** The range of core HTTP API versions this app can use */
export const MIN_API = 1;
export const MAX_API = 1;

export const compatible = (api: number | undefined): boolean => api !== undefined && api >= MIN_API && api <= MAX_API;

export type StateInput = {
  port: number;
  desktopVersion: string;
  /** The latest probe of the core's port; null before the first one */
  probe: Probe | null;
  /** The core process is running */
  coreAlive: boolean;
  /** Cores keep ending before they answer */
  startFailed: boolean;
  /** The desktop app's login item exists */
  atLogin: boolean;
  log: string;
};

export function loadingState(port: number, desktopVersion: string): HubState {
  return { kind: 'loading', core: { port, atLogin: false }, desktopVersion, minApi: MIN_API, maxApi: MAX_API };
}

export function hubState(i: StateInput): HubState {
  const p = i.probe;
  let kind: Kind;
  if (p?.state === 'running') kind = compatible(p.api) ? 'running' : 'incompatible';
  // A hung core of the app's own probes as foreign until the app replaces it
  else if (p?.state === 'foreign' && !i.coreAlive) kind = 'foreign';
  else if (i.startFailed) kind = 'startFailed';
  else if (p === null) kind = 'loading';
  else kind = 'stopped';

  const core: HubState['core'] = { port: i.port, atLogin: i.atLogin };
  if (p?.state === 'running') {
    core.version = p.version;
    core.api = p.api;
  }
  return {
    kind,
    core,
    desktopVersion: i.desktopVersion,
    minApi: MIN_API,
    maxApi: MAX_API,
    ...(kind === 'startFailed' ? { log: i.log } : {}),
  };
}

/** The state with the updater's phase on it; idle leaves update out */
export function withUpdate(s: HubState, u: { phase: 'idle' } | UpdateView): HubState {
  const { update: _, ...rest } = s;
  if (u.phase === 'idle') return rest;
  return { ...rest, update: { version: u.version, phase: u.phase, ...(u.log ? { log: u.log } : {}), ...(u.reason ? { reason: u.reason } : {}) } };
}
