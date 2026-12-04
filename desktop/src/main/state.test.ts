import { describe, expect, it } from 'vitest';
import type { EnsureResult, StatusJson } from '../core-api.ts';
import { compatible, hubState, loadingState, MAX_API, MIN_API, type StateInput } from './state.ts';

const status = (over: Partial<StatusJson> = {}): StatusJson => ({
  version: '0.1.0',
  api: 1,
  port: 7800,
  state: 'stopped',
  manager: 'logon',
  autostart: true,
  linger: null,
  launcher: null,
  dataDir: '/data',
  log: '/data/logs/hub.log',
  ...over,
});
const running = (over: Partial<StatusJson> = {}) => status({ state: 'running', runningVersion: '0.1.0', runningApi: 1, pid: 1, ...over });
const failed = (reason: 'foreign' | 'start-failed' | 'autostart-failed'): EnsureResult => ({ ok: false, reason, message: 'x', log: '/data/logs/hub.log' });
const ok: EnsureResult = { ok: true, action: 'none', message: 'x' };

const input = (over: Partial<StateInput>): StateInput => ({
  port: 7800,
  desktopVersion: '0.1.0',
  status: null,
  ensure: null,
  wrongLocation: false,
  notInstalled: false,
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

describe('hubState kind', () => {
  it('starts as loading', () => {
    expect(loadingState(7801, '0.1.0')).toMatchObject({ kind: 'loading', notices: [], core: { port: 7801 }, minApi: 1, maxApi: 1 });
  });

  it('running shows the running core version and API', () => {
    const s = hubState(input({ status: running({ runningVersion: '0.0.9' }), ensure: ok }));
    expect(s).toEqual({
      kind: 'running',
      notices: [],
      core: { port: 7800, autostart: true, version: '0.0.9', api: 1 },
      desktopVersion: '0.1.0',
      minApi: 1,
      maxApi: 1,
    });
  });

  it('stopped', () => {
    const s = hubState(input({ status: status(), ensure: ok }));
    expect(s.kind).toBe('stopped');
    expect(s.core.version).toBeUndefined();
    expect(s.log).toBeUndefined();
  });

  it('stopped when getStatus threw', () => {
    expect(hubState(input({ status: null })).kind).toBe('stopped');
  });

  it('foreign, even when ensure failed to start', () => {
    expect(hubState(input({ status: status({ state: 'foreign' }), ensure: failed('start-failed') })).kind).toBe('foreign');
    expect(hubState(input({ status: status({ state: 'foreign' }), ensure: failed('foreign') })).kind).toBe('foreign');
  });

  it('startFailed when stopped after ensure could not start the core, with the log', () => {
    const s = hubState(input({ status: status(), ensure: failed('start-failed') }));
    expect(s.kind).toBe('startFailed');
    expect(s.log).toBe('/data/logs/hub.log');
  });

  it('running once polled after a failed start', () => {
    expect(hubState(input({ status: running(), ensure: failed('start-failed') })).kind).toBe('running');
  });

  it('incompatible with autostart unavailable keeps incompatible and adds the notice', () => {
    const s = hubState(input({ status: running({ runningVersion: '9.9.9', runningApi: 2, autostart: null }) }));
    expect(s.kind).toBe('incompatible');
    expect(s.notices).toEqual(['autostartUnavailable']);
    expect(s.core).toMatchObject({ version: '9.9.9', api: 2 });
  });

  it('incompatible for an API older than this app supports', () => {
    expect(hubState(input({ status: running({ runningApi: 0 }) })).kind).toBe('incompatible');
  });
});

describe('hubState notices', () => {
  it('autostartFailed comes from ensure and carries the log', () => {
    const s = hubState(input({ status: running(), ensure: failed('autostart-failed') }));
    expect(s.kind).toBe('running');
    expect(s.notices).toEqual(['autostartFailed']);
    expect(s.log).toBe('/data/logs/hub.log');
  });

  it('autostartUnavailable when the status says there is no login item manager', () => {
    expect(hubState(input({ status: status({ autostart: null }) })).notices).toEqual(['autostartUnavailable']);
    expect(hubState(input({ status: status({ autostart: false }) })).notices).toEqual([]);
  });

  it('wrongLocation and notInstalled', () => {
    expect(hubState(input({ status: status(), wrongLocation: true })).notices).toEqual(['wrongLocation']);
    expect(hubState(input({ status: status(), notInstalled: true })).notices).toEqual(['notInstalled']);
  });
});
