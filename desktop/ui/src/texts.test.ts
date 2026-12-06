import { describe, expect, it } from 'vitest';
import { KINDS, type HubState } from './hub-state.ts';
import { body, parts, title, TITLES, updateLine } from './texts.ts';

const state = (over: Partial<HubState> = {}): HubState => ({
  kind: 'running',
  core: { version: '0.2.0', api: 1, port: 7800, atLogin: true },
  log: '/data/logs/hub.log',
  ...over,
});

const everything = (s: HubState): string => [title(s), ...body(s), updateLine(s)?.text ?? ''].join('\n');

describe('texts', () => {
  it('has exactly the four kinds', () => {
    expect(Object.keys(TITLES).sort()).toEqual(['loading', 'running', 'startFailed', 'stopped']);
    expect([...KINDS].sort()).toEqual(['loading', 'running', 'startFailed', 'stopped']);
  });

  it('loading', () => {
    expect(title(state({ kind: 'loading' }))).toBe('Checking the core…');
    expect(body(state({ kind: 'loading' }))).toEqual([]);
  });

  it('running shows the version, API, address and whether the app starts at login', () => {
    expect(title(state())).toBe('The core is running');
    expect(body(state())).toEqual(['Version 0.2.0 (API 1) · http://127.0.0.1:7800 · Alweice Hub starts at login: yes']);
    expect(body(state({ core: { version: '0.2.0', api: 1, port: 50123, atLogin: false } }))).toEqual([
      'Version 0.2.0 (API 1) · http://127.0.0.1:50123 · Alweice Hub starts at login: no',
    ]);
  });

  it('stopped says the app is starting the core again', () => {
    expect(title(state({ kind: 'stopped' }))).toBe('The core is not running');
    expect(body(state({ kind: 'stopped' }))).toEqual(['Alweice Hub is starting it again.']);
  });

  it('startFailed says the app keeps trying and points to the log', () => {
    expect(title(state({ kind: 'startFailed' }))).toBe('The core keeps stopping');
    expect(body(state({ kind: 'startFailed' }))).toEqual(['Alweice Hub keeps trying to start it. See the log: /data/logs/hub.log']);
    expect(body(state({ kind: 'startFailed', log: '' }))).toEqual(['Alweice Hub keeps trying to start it.']);
  });

  it('splits commands out of the text', () => {
    expect(parts('Run `alweice-hub status`.')).toEqual([
      { text: 'Run ', code: false },
      { text: 'alweice-hub status', code: true },
      { text: '.', code: false },
    ]);
  });

  it('never shows the texts of the old window', () => {
    const phases = ['available', 'downloading', 'failed'] as const;
    for (const kind of KINDS) {
      for (const phase of phases) {
        const text = everything(state({ kind, update: { version: '0.3.0', phase, log: '/data/logs' } }));
        expect(text).not.toContain('This app is');
        expect(text).not.toContain('installer is still running');
        expect(text).not.toContain('in use');
        expect(text).not.toContain("can't use");
      }
    }
  });

  describe('updateLine', () => {
    const available = { version: '0.3.0', phase: 'available' as const };

    it('adds a line under every kind but loading, and leaves the rest as it was', () => {
      for (const kind of KINDS) {
        const line = updateLine(state({ kind, update: available }));
        if (kind === 'loading') expect(line).toBeNull();
        else expect(line).toEqual({ text: 'Version 0.3.0 is available', button: 'Update', disabled: false });
        expect(body(state({ kind, update: available }))).toEqual(body(state({ kind })));
        expect(title(state({ kind, update: available }))).toBe(title(state({ kind })));
      }
    });

    it('is null without a newer version', () => {
      expect(updateLine(state())).toBeNull();
    });

    it('greys out the button as Downloading… while the update runs', () => {
      expect(updateLine(state({ update: { version: '0.3.0', phase: 'downloading' } }))).toEqual({
        text: 'Version 0.3.0 is available',
        button: 'Downloading…',
        disabled: true,
      });
    });

    it('says the update failed and where the log is, with Update to try again', () => {
      expect(updateLine(state({ update: { version: '0.3.0', phase: 'failed', log: '/data/logs' } }))).toEqual({
        text: 'Update failed. See /data/logs',
        button: 'Update',
        disabled: false,
      });
      expect(updateLine(state({ update: { version: '0.3.0', phase: 'failed' } }))).toEqual({
        text: 'Update failed.',
        button: 'Update',
        disabled: false,
      });
    });
  });
});
