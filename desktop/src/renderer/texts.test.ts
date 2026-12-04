import { describe, expect, it } from 'vitest';
import { KINDS, NOTICES, type HubState } from '../hub-state.ts';
import { body, notice, parts, title } from './texts.ts';

const state = (over: Partial<HubState> = {}): HubState => ({
  kind: 'running',
  notices: [],
  core: { port: 7800, autostart: true, version: '0.1.0', api: 1 },
  desktopVersion: '0.1.0',
  minApi: 1,
  maxApi: 1,
  log: '/data/logs/hub.log',
  ...over,
});

describe('texts', () => {
  it('has a title for every kind', () => {
    for (const kind of KINDS) expect(title(state({ kind }))).toMatch(/\S/);
  });

  it('has a body for every kind but loading', () => {
    for (const kind of KINDS) {
      if (kind !== 'loading') expect(body(state({ kind })).join('')).toMatch(/\S/);
    }
  });

  it('has text for every notice', () => {
    for (const n of NOTICES) expect(notice(n, state())).toMatch(/\S/);
  });

  it('fills in the values', () => {
    expect(title(state({ kind: 'foreign', core: { port: 7801, autostart: true } }))).toBe('Port 7801 is in use');
    expect(body(state())).toEqual(['Version 0.1.0 (API 1) · port 7800 · starts at login: yes']);
    expect(body(state({ core: { port: 7800, autostart: null, version: '0.0.9', api: 1 } }))).toEqual([
      'Version 0.0.9 (API 1) · port 7800 · starts at login: unavailable',
      'This app is 0.1.0.',
    ]);
    expect(body(state({ kind: 'incompatible', core: { port: 7800, autostart: true, version: '9.9.9', api: 2 } }))[0]).toContain(
      'The core is version 9.9.9 (API 2); this app is 0.1.0 and needs API 1–1.',
    );
  });

  it('points to the log when there is one', () => {
    expect(body(state({ kind: 'startFailed' }))).toEqual(['See the log: /data/logs/hub.log']);
    expect(notice('autostartFailed', state())).toBe('Could not set the core to start at login. See the log: /data/logs/hub.log');
  });

  it('leaves out "See the log" without a log', () => {
    const { log: _, ...noLog } = state();
    expect(body({ ...noLog, kind: 'startFailed' }).join(' ')).not.toContain('See the log');
    expect(notice('autostartFailed', noLog)).not.toContain('See the log');
    expect(body(state({ kind: 'startFailed', log: '' })).join(' ')).not.toContain('See the log');
  });

  it('splits commands out of the text', () => {
    expect(parts('Start it with `alweice-hub start`.')).toEqual([
      { text: 'Start it with ', code: false },
      { text: 'alweice-hub start', code: true },
      { text: '.', code: false },
    ]);
  });
});
