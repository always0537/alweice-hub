import { describe, expect, it } from 'vitest';
import type { Probe } from '../core-api.ts';
import { compatible, hubState, loadingState, MAX_API, MIN_API, withUpdate, type StateInput } from './state.ts';

const running = (over: Partial<Extract<Probe, { state: 'running' }>> = {}): Probe => ({ state: 'running', version: '0.1.0', api: 1, pid: 1, ...over });

const input = (over: Partial<StateInput>): StateInput => ({
  port: 7800,
  desktopVersion: '0.1.0',
  probe: null,
  coreAlive: true,
  startFailed: false,
  atLogin: true,
  log: '/data/logs/hub.log',
  ...over,
});

describe('compatible', () => {
  it('accepts only the API range this app supports', () => {
    expect([MIN_API, MAX_API]).toEqual([1, 1]);
    expect(compatible(0)).toBe(false);
    expect(compatible(1)).toBe(true);
    expect(compatible(2)).toBe(false);
    expect(compatible(undefined)).toBe(false);
  });
});

describe('hubState', () => {
  it('starts as loading', () => {
    expect(loadingState(7801, '0.1.0')).toEqual({ kind: 'loading', core: { port: 7801, atLogin: false }, desktopVersion: '0.1.0', minApi: 1, maxApi: 1 });
    expect(hubState(input({ probe: null })).kind).toBe('loading');
  });

  it('running shows the core version and API, the port and the login item', () => {
    expect(hubState(input({ port: 50123, probe: running({ version: '0.0.9' }), atLogin: false }))).toEqual({
      kind: 'running',
      core: { port: 50123, atLogin: false, version: '0.0.9', api: 1 },
      desktopVersion: '0.1.0',
      minApi: 1,
      maxApi: 1,
    });
  });

  it('incompatible for an API outside the range', () => {
    expect(hubState(input({ probe: running({ api: 2 }) }))).toMatchObject({ kind: 'incompatible', core: { version: '0.1.0', api: 2 } });
    expect(hubState(input({ probe: running({ api: 0 }) })).kind).toBe('incompatible');
  });

  it('stopped while the app starts its core again', () => {
    const s = hubState(input({ probe: { state: 'stopped' }, coreAlive: false }));
    expect(s.kind).toBe('stopped');
    expect(s.core.version).toBeUndefined();
    expect(s.log).toBeUndefined();
  });

  it('foreign when another program holds the port and the core is not running', () => {
    expect(hubState(input({ probe: { state: 'foreign' }, coreAlive: false })).kind).toBe('foreign');
    expect(hubState(input({ probe: { state: 'foreign' }, coreAlive: false, startFailed: true })).kind).toBe('foreign');
  });

  it('not foreign while its own core runs but does not answer', () => {
    expect(hubState(input({ probe: { state: 'foreign' }, coreAlive: true })).kind).toBe('stopped');
  });

  it('startFailed when cores keep ending before they answer, with the log', () => {
    const s = hubState(input({ probe: { state: 'stopped' }, coreAlive: false, startFailed: true }));
    expect(s.kind).toBe('startFailed');
    expect(s.log).toBe('/data/logs/hub.log');
    expect(hubState(input({ probe: null, startFailed: true })).kind).toBe('startFailed');
  });

  it('running as soon as a core answers', () => {
    expect(hubState(input({ probe: running(), startFailed: true })).kind).toBe('running');
  });
});

describe('withUpdate', () => {
  const base = hubState(input({ probe: running() }));

  it('adds the update while there is a newer version and takes it off when idle', () => {
    const s = withUpdate(base, { phase: 'available', version: '0.3.0' });
    expect(s).toEqual({ ...base, update: { version: '0.3.0', phase: 'available' } });
    expect(withUpdate(s, { phase: 'idle' })).toEqual(base);
  });

  it('carries why Update could not start', () => {
    expect(withUpdate(base, { phase: 'failed', version: '0.3.0', log: '/l', reason: 'installerRunning' }).update).toEqual({ version: '0.3.0', phase: 'failed', log: '/l', reason: 'installerRunning' });
  });

  it('carries the log of a failed update', () => {
    expect(withUpdate(base, { phase: 'failed', version: '0.3.0', log: '/data/logs' }).update).toEqual({ version: '0.3.0', phase: 'failed', log: '/data/logs' });
  });
});
