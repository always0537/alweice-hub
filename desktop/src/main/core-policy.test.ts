import { describe, expect, it } from 'vitest';
import { coreEnv, HEALTHY_MS, initialHealth, killMethod, nextDelay, onExit, onProbe, onStarted, ownProbe, shouldKill, STARTUP_MS, takeLines, testHooks, type Health } from './core-policy.ts';

describe('nextDelay', () => {
  it('doubles from 1 second and stops at 30', () => {
    expect([1, 2, 3, 4, 5, 6, 7, 20].map(nextDelay)).toEqual([1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
  });
});

describe('shouldKill', () => {
  it('is true from the third missed probe', () => {
    expect([0, 1, 2, 3, 4].map(shouldKill)).toEqual([false, false, false, true, true]);
  });
});

/** Starts a core at `at`, applies the probe answers, then ends it at `end` */
function life(h: Health, at: number, probes: boolean[], end: number) {
  let next = onStarted(h, at);
  for (const p of probes) next = onProbe(next, p, at);
  return onExit(next, end);
}

describe('restarting the core', () => {
  it('backs off on failures in a row', () => {
    let h = initialHealth();
    const delays: number[] = [];
    for (let i = 0; i < 4; i++) {
      const r = life(h, i * 1000, [true], i * 1000 + 10);
      delays.push(r.delay);
      h = r.health;
    }
    expect(delays).toEqual([1000, 2000, 4000, 8000]);
  });

  it('starts the backoff over only after a core that answered and lived 60 seconds', () => {
    let h = initialHealth();
    for (let i = 0; i < 3; i++) h = life(h, 0, [true], 10).health;
    expect(h.failures).toBe(3);
    expect(life(h, 0, [true], HEALTHY_MS - 1).delay).toBe(8000);
    expect(life(h, 0, [true], HEALTHY_MS).delay).toBe(1000);
  });

  it('does not count 60 seconds of a core that never answered as healthy', () => {
    let h = initialHealth();
    for (let i = 0; i < 3; i++) h = life(h, 0, [true], 10).health;
    expect(life(h, 0, [false, false], HEALTHY_MS * 2).delay).toBe(8000);
  });

  it('counts missed probes of a core that answered and resets them on an answer', () => {
    let h = onProbe(onStarted(initialHealth(), 0), true, 0);
    h = onProbe(onProbe(h, false, 5000), false, 10000);
    expect(h.misses).toBe(2);
    expect(onProbe(h, true, 15000).misses).toBe(0);
    expect(shouldKill(onProbe(h, false, 15000).misses)).toBe(true);
  });

  it('gives a core that has not answered yet time to start before its probes count', () => {
    let h = onStarted(initialHealth(), 0);
    for (const t of [5000, 10000, STARTUP_MS - 1]) h = onProbe(h, false, t);
    expect(h.misses).toBe(0);
    for (const t of [STARTUP_MS, STARTUP_MS + 5000, STARTUP_MS + 10000]) h = onProbe(h, false, t);
    expect(shouldKill(h.misses)).toBe(true);
  });
});

describe('startFailed', () => {
  it('comes after the third core in a row that ended without answering', () => {
    let h = initialHealth();
    const seen: boolean[] = [];
    for (let i = 0; i < 4; i++) {
      h = life(h, 0, [], 10).health;
      seen.push(h.startFailed);
    }
    expect(seen).toEqual([false, false, true, true]);
  });

  it('does not come when one of them answered', () => {
    let h = initialHealth();
    h = life(h, 0, [], 10).health;
    h = life(h, 0, [true], 10).health;
    h = life(h, 0, [], 10).health;
    h = life(h, 0, [], 10).health;
    expect(h.startFailed).toBe(false);
  });

  it('clears as soon as a core answers once', () => {
    let h = initialHealth();
    for (let i = 0; i < 3; i++) h = life(h, 0, [], 10).health;
    expect(h.startFailed).toBe(true);
    h = onProbe(onStarted(h, 0), true, 0);
    expect(h.startFailed).toBe(false);
    expect(h.silentExits).toBe(0);
  });
});

describe('killMethod', () => {
  it('terminates on Windows and sends SIGKILL elsewhere', () => {
    expect(killMethod('win32', 42)).toBe('terminate');
    expect(killMethod('darwin', 42)).toBe('sigkill');
    expect(killMethod('linux', 42)).toBe('sigkill');
  });

  it('sends nothing on macOS or Linux without a pid, and still terminates on Windows', () => {
    expect(killMethod('darwin', undefined)).toBe('none');
    expect(killMethod('linux', undefined)).toBe('none');
    expect(killMethod('win32', undefined)).toBe('terminate');
  });
});

describe('testHooks', () => {
  const env = {
    ALWEICE_HUB_TEST_CORE_ENTRY: '/x/crash-core.mjs',
    ALWEICE_HUB_TEST_NO_PARENT_PID: '1',
    ALWEICE_HUB_TEST_DEFAULT_PORT: '7801',
    ALWEICE_HUB_DRAG_PROTOTYPE: '1',
  };

  it('reads the test settings when the app is not packaged', () => {
    expect(testHooks(false, env)).toEqual({ coreEntry: '/x/crash-core.mjs', noParentPid: true, defaultPort: 7801, dragPrototype: true });
    expect(testHooks(false, {})).toEqual({ coreEntry: null, noParentPid: false, defaultPort: null, dragPrototype: false });
  });

  it('ignores a default port that is not 1 to 65535', () => {
    for (const bad of ['0', '65536', 'x', '78.1', ''])
      expect(testHooks(false, { ALWEICE_HUB_TEST_DEFAULT_PORT: bad }).defaultPort).toBeNull();
  });

  it('ignores them all in a packaged app', () => {
    expect(testHooks(true, env)).toEqual({ coreEntry: null, noParentPid: false, defaultPort: null, dragPrototype: false });
  });
});

describe('coreEnv', () => {
  it("passes the user's environment on with the port and the app's pid, without the Electron and launcher variables", () => {
    const base = { HUB_DATA_DIR: '/d', HUB_SERVICE_NAME: 'alweice-hub-test-x', ELECTRON_RUN_AS_NODE: '1', ALWEICE_HUB_LAUNCHER: '/l', PATH: '/bin' };
    expect(coreEnv(base, 7801, 42)).toEqual({
      HUB_DATA_DIR: '/d',
      HUB_SERVICE_NAME: 'alweice-hub-test-x',
      PATH: '/bin',
      ALWEICE_HUB_PORT: '7801',
      ALWEICE_HUB_PARENT_PID: '42',
    });
    expect(base.ELECTRON_RUN_AS_NODE).toBe('1');
  });

  it('leaves the parent pid out when asked to', () => {
    expect(coreEnv({ ALWEICE_HUB_PARENT_PID: '9' }, 7801, null)).toEqual({ ALWEICE_HUB_PORT: '7801' });
  });
});

describe('ownProbe', () => {
  it("takes a core answering with another pid for another program's", () => {
    const running = { state: 'running' as const, pid: 42, version: '0.1.0', api: 1 };
    expect(ownProbe(running, 42)).toBe(running);
    expect(ownProbe(running, 43)).toEqual({ state: 'foreign' });
    expect(ownProbe(running, undefined)).toEqual({ state: 'foreign' });
    expect(ownProbe({ state: 'stopped' }, 42)).toEqual({ state: 'stopped' });
  });
});

describe('takeLines', () => {
  it('keeps an unfinished line for the next chunk', () => {
    let t = takeLines('', 'one\ntw');
    expect(t).toEqual({ lines: 'one\n', pending: 'tw' });
    t = takeLines(t.pending, 'o\nthree\n');
    expect(t).toEqual({ lines: 'two\nthree\n', pending: '' });
    expect(takeLines('a', 'b')).toEqual({ lines: '', pending: 'ab' });
  });
});
