export type PortProbe = 'running' | 'stopped' | 'foreign';

/**
 * The next step in picking the core's port. A port given with --port is always used. Otherwise the default port is
 * probed; anything on it is first handed to stopCore, which ends this user's own core (a hung one included) and
 * reports foreign for anything else. Only then does the app move to a free port.
 */
export function portStep(i: { fixed: boolean; probe?: PortProbe; stop?: { foreign: boolean } }): 'fixed' | 'probe' | 'stop' | 'default' | 'free' {
  if (i.fixed) return 'fixed';
  if (i.probe === undefined) return 'probe';
  if (i.probe === 'stopped') return 'default';
  if (i.stop === undefined) return 'stop';
  return i.stop.foreign ? 'free' : 'default';
}
