import { describe, expect, it } from 'vitest';
import { KINDS, type HubState } from '../hub-state.ts';
import { body, parts, title } from './texts.ts';

const state = (over: Partial<HubState> = {}): HubState => ({
  kind: 'running',
  core: { port: 7800, atLogin: true, version: '0.1.0', api: 1 },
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

  it('running shows the address and whether the app starts at login', () => {
    expect(body(state())).toEqual(['Version 0.1.0 (API 1) · http://127.0.0.1:7800 · Alweice Hub starts at login: yes']);
    expect(body(state({ core: { port: 50123, atLogin: false, version: '0.0.9', api: 1 } }))).toEqual([
      'Version 0.0.9 (API 1) · http://127.0.0.1:50123 · Alweice Hub starts at login: no',
      'This app is 0.1.0.',
    ]);
  });

  it('stopped says the app is starting the core, not to run a command', () => {
    expect(title(state({ kind: 'stopped' }))).toBe('The core is not running');
    expect(body(state({ kind: 'stopped' }))).toEqual(['Alweice Hub is starting it again.']);
    expect(body(state({ kind: 'stopped' })).join(' ')).not.toContain('alweice-hub start');
  });

  it('foreign names the port', () => {
    expect(title(state({ kind: 'foreign', core: { port: 7801, atLogin: true } }))).toBe('Port 7801 is in use');
  });

  it('startFailed says the app keeps trying and points to the log', () => {
    expect(title(state({ kind: 'startFailed' }))).toBe('The core keeps stopping');
    expect(body(state({ kind: 'startFailed' }))).toEqual(['Alweice Hub keeps trying to start it. See the log: /data/logs/hub.log']);
  });

  it('leaves out "See the log" without a log', () => {
    const { log: _, ...noLog } = state();
    expect(body({ ...noLog, kind: 'startFailed' })).toEqual(['Alweice Hub keeps trying to start it.']);
    expect(body(state({ kind: 'startFailed', log: '' }))).toEqual(['Alweice Hub keeps trying to start it.']);
  });

  it('incompatible asks to reinstall the app, not to update an npm core', () => {
    const text = body(state({ kind: 'incompatible', core: { port: 7800, atLogin: true, version: '9.9.9', api: 2 } }));
    expect(text).toEqual(['The core is version 9.9.9 (API 2); this app is 0.1.0 and needs API 1–1. Reinstall Alweice Hub.']);
    expect(text.join(' ')).not.toContain('npm i -g');
  });

  it('splits commands out of the text', () => {
    expect(parts('Run `alweice-hub status`.')).toEqual([
      { text: 'Run ', code: false },
      { text: 'alweice-hub status', code: true },
      { text: '.', code: false },
    ]);
  });
});
