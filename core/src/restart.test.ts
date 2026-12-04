import { describe, expect, it } from 'vitest';
import { decideRestart, type Action, type Mode, type Registered, type Running } from './restart.ts';

const SELF = '0.2.0';
const same: Running = { state: 'running', version: SELF };
const old: Running = { state: 'running', version: '0.1.0' };
const stopped: Running = { state: 'stopped' };
const foreign: Running = { state: 'foreign' };
const modes: Mode[] = ['start', 'install', 'install-if-none'];
const regs: Registered[] = ['none', 'self', 'other'];

describe('decideRestart', () => {
  it('reports a foreign program on the port in every mode', () => {
    for (const mode of modes) for (const reg of regs) expect(decideRestart(mode, reg, foreign, SELF)).toBe('foreign');
  });

  it('install registers this copy whatever is registered', () => {
    for (const reg of regs) {
      expect(decideRestart('install', reg, stopped, SELF)).toBe('install-self');
      expect(decideRestart('install', reg, same, SELF)).toBe('register-self');
      expect(decideRestart('install', reg, old, SELF)).toBe('install-self');
    }
  });

  const rows: [Mode, Registered, Running, Action][] = [
    ['start', 'self', same, 'none'],
    ['start', 'self', old, 'restart-self'],
    ['start', 'self', stopped, 'start-self'],
    ['start', 'other', same, 'none'],
    ['start', 'other', old, 'none'],
    ['start', 'other', stopped, 'start-registered'],
    ['start', 'none', same, 'none'],
    ['start', 'none', old, 'none'],
    ['start', 'none', stopped, 'start-self'],
    ['install-if-none', 'self', same, 'none'],
    ['install-if-none', 'self', old, 'restart-self'],
    ['install-if-none', 'self', stopped, 'start-self'],
    ['install-if-none', 'other', same, 'none'],
    ['install-if-none', 'other', old, 'none'],
    ['install-if-none', 'other', stopped, 'start-registered'],
    ['install-if-none', 'none', same, 'register-self'],
    ['install-if-none', 'none', old, 'register-self'],
    ['install-if-none', 'none', stopped, 'install-self'],
  ];
  it.each(rows)('%s, registered %s, running %o → %s', (mode, reg, running, action) => {
    expect(decideRestart(mode, reg, running, SELF)).toBe(action);
  });
});
