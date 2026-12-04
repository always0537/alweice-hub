import type { EnsureResult, StatusJson } from '../core-api.ts';
import type { HubState, Kind, Notice } from '../hub-state.ts';

/** The range of core HTTP API versions this app can use */
export const MIN_API = 1;
export const MAX_API = 1;

export const compatible = (api: number | undefined): boolean => api !== undefined && api >= MIN_API && api <= MAX_API;

export type StateInput = {
  port: number;
  desktopVersion: string;
  /** The latest getStatus; null when it threw */
  status: StatusJson | null;
  /** The one ensure made when the app opened; null when it was skipped or threw */
  ensure: EnsureResult | null;
  wrongLocation: boolean;
  notInstalled: boolean;
};

export function loadingState(port: number, desktopVersion: string): HubState {
  return { kind: 'loading', notices: [], core: { port, autostart: null }, desktopVersion, minApi: MIN_API, maxApi: MAX_API };
}

export function hubState(i: StateInput): HubState {
  const s = i.status;
  const failed = i.ensure && !i.ensure.ok ? i.ensure : null;

  let kind: Kind;
  if (s?.state === 'foreign') kind = 'foreign';
  else if (s?.state === 'running') kind = compatible(s.runningApi) ? 'running' : 'incompatible';
  else kind = failed?.reason === 'start-failed' ? 'startFailed' : 'stopped';

  const notices: Notice[] = [];
  if (failed?.reason === 'autostart-failed') notices.push('autostartFailed');
  if (s && s.autostart === null) notices.push('autostartUnavailable');
  if (i.wrongLocation) notices.push('wrongLocation');
  if (i.notInstalled) notices.push('notInstalled');

  const core: HubState['core'] = { port: i.port, autostart: s ? s.autostart : null };
  if (kind === 'running' || kind === 'incompatible') {
    if (s?.runningVersion !== undefined) core.version = s.runningVersion;
    if (s?.runningApi !== undefined) core.api = s.runningApi;
  }

  return {
    kind,
    notices,
    core,
    desktopVersion: i.desktopVersion,
    minApi: MIN_API,
    maxApi: MAX_API,
    ...(failed ? { log: failed.log } : {}),
  };
}
