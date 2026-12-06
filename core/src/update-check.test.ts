import { EventEmitter } from 'node:events';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { logFile } from './config.ts';
import { checkDue, checkNpm, DIST_TAGS_URL, runUpdateCheck, scheduleNpmCheck, startBackgroundCheck, updateCheckEnabled } from './update-check.ts';
import { readUpdateFile, updateFilePath, writeUpdateFile } from './update-file.ts';

const NOW = new Date('2026-12-06T08:00:00.000Z');
const HOUR = 60 * 60 * 1000;

afterEach(() => {
  rmSync(updateFilePath(), { force: true });
  rmSync(logFile(), { force: true });
  vi.useRealTimers();
});

const answer = (body: unknown, status = 200) => vi.fn(async () => new Response(JSON.stringify(body), { status })) as unknown as typeof fetch;
const logText = () => {
  try {
    return readFileSync(logFile(), 'utf8');
  } catch {
    return '';
  }
};

describe('checkNpm', () => {
  it('records the attempt, the check and the version npm calls latest', async () => {
    const fetch = answer({ latest: '0.3.0', next: '0.4.0' });
    await checkNpm({ fetch, now: () => NOW });
    expect(fetch).toHaveBeenCalledWith(DIST_TAGS_URL, expect.objectContaining({ signal: expect.any(AbortSignal) }));
    expect(readUpdateFile()).toEqual({ attemptedAt: NOW.toISOString(), checkedAt: NOW.toISOString(), latest: '0.3.0' });
    expect(logText()).toBe('');
  });

  it('keeps the last good result when latest is not x.y.z', async () => {
    writeUpdateFile({ checkedAt: '2026-12-01T00:00:00.000Z', latest: '0.2.0' });
    for (const latest of ['abc', '0.4.0-beta.1', 4, undefined]) await checkNpm({ fetch: answer({ latest }), now: () => NOW });
    expect(readUpdateFile()).toEqual({ attemptedAt: NOW.toISOString(), checkedAt: '2026-12-01T00:00:00.000Z', latest: '0.2.0' });
    expect(logText().trim().split('\n')).toHaveLength(4);
  });

  it.each([
    ['a status other than 200', answer({ error: 'not found' }, 404), '404'],
    ['a network error', (async () => Promise.reject(new TypeError('fetch failed'))) as unknown as typeof fetch, 'fetch failed'],
    ['a body that is not JSON', (async () => new Response('<html>')) as unknown as typeof fetch, 'npm:'],
  ])('only records the attempt and one log line on %s', async (_, fetch, logged) => {
    await expect(checkNpm({ fetch, now: () => NOW })).resolves.toBeUndefined();
    expect(readUpdateFile()).toEqual({ attemptedAt: NOW.toISOString() });
    expect(logText().trim().split('\n')).toHaveLength(1);
    expect(logText()).toContain(logged);
  });

  it('records the attempt before npm answers, so status does not start a second check meanwhile', async () => {
    writeUpdateFile({ attemptedAt: '2026-12-01T00:00:00.000Z', checkedAt: '2026-12-01T00:00:00.000Z', latest: '0.2.0' });
    let seen: unknown;
    const peek = (async () => {
      seen = readUpdateFile();
      return new Response('{"latest":"0.3.0"}');
    }) as unknown as typeof fetch;
    await checkNpm({ fetch: peek, now: () => NOW });
    expect(seen).toEqual({ attemptedAt: NOW.toISOString(), checkedAt: '2026-12-01T00:00:00.000Z', latest: '0.2.0' });
    expect(readUpdateFile()).toEqual({ attemptedAt: NOW.toISOString(), checkedAt: NOW.toISOString(), latest: '0.3.0' });
  });

  it('gives up at the timeout, even when fetch ignores the signal', async () => {
    const hang = (() => new Promise(() => {})) as unknown as typeof fetch;
    const started = Date.now();
    await checkNpm({ fetch: hang, now: () => NOW, timeoutMs: 100 });
    expect(Date.now() - started).toBeLessThan(5000);
    expect(readUpdateFile()).toEqual({ attemptedAt: NOW.toISOString() });
    expect(logText()).toContain('no answer within 100 ms');
  });
});

describe('checkDue', () => {
  it('is due with no attempt, an attempt 6 hours old or one in the future', () => {
    expect(checkDue({}, NOW)).toBe(true);
    expect(checkDue({ attemptedAt: null }, NOW)).toBe(true);
    expect(checkDue({ attemptedAt: 'garbage' }, NOW)).toBe(true);
    expect(checkDue({ attemptedAt: new Date(NOW.getTime() - 6 * HOUR).toISOString() }, NOW)).toBe(true);
    expect(checkDue({ attemptedAt: new Date(NOW.getTime() + HOUR).toISOString() }, NOW)).toBe(true);
    expect(checkDue({ attemptedAt: new Date(NOW.getTime() - 6 * HOUR + 1000).toISOString() }, NOW)).toBe(false);
  });
});

describe('scheduleNpmCheck', () => {
  it('checks 30 s after start, skips while the last attempt is recent, and checks after a sleep', async () => {
    vi.useFakeTimers({ now: NOW });
    const check = vi.fn(async () => {
      writeUpdateFile({ attemptedAt: new Date().toISOString() });
    });
    const s = scheduleNpmCheck({ check });
    await vi.advanceTimersByTimeAsync(29 * 1000);
    expect(check).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1000);
    expect(check).toHaveBeenCalledTimes(1);

    // Ten-minute looks within 6 hours of the attempt do nothing
    await vi.advanceTimersByTimeAsync(5 * HOUR);
    expect(check).toHaveBeenCalledTimes(1);

    // The machine sleeps 7 hours: timers don't run, the clock jumps
    vi.setSystemTime(Date.now() + 7 * HOUR);
    await vi.advanceTimersByTimeAsync(10 * 60 * 1000);
    expect(check).toHaveBeenCalledTimes(2);
    s.stop();
    await vi.advanceTimersByTimeAsync(24 * HOUR);
    expect(check).toHaveBeenCalledTimes(2);
  });

  it('does not check 30 s after start when another process checked recently', async () => {
    vi.useFakeTimers({ now: NOW });
    writeUpdateFile({ attemptedAt: new Date(NOW.getTime() - HOUR).toISOString() });
    const check = vi.fn(async () => {});
    scheduleNpmCheck({ check });
    await vi.advanceTimersByTimeAsync(60 * 1000);
    expect(check).not.toHaveBeenCalled();
  });

  it('unrefs its timers so they never keep the process alive', () => {
    const unref = vi.fn();
    const setTimeout = vi.fn((fn: () => void) => {
      fn();
      return { unref };
    });
    const setInterval = vi.fn(() => ({ unref }));
    scheduleNpmCheck({ check: async () => {}, setTimeout, setInterval, now: () => NOW });
    expect(setTimeout).toHaveBeenCalledWith(expect.any(Function), 30 * 1000);
    expect(setInterval).toHaveBeenCalledWith(expect.any(Function), 10 * 60 * 1000);
    expect(unref).toHaveBeenCalledTimes(2);
  });
});

describe('updateCheckEnabled', () => {
  it('is off only with HUB_UPDATE_CHECK=off', () => {
    expect(updateCheckEnabled({})).toBe(true);
    expect(updateCheckEnabled({ HUB_UPDATE_CHECK: 'on' })).toBe(true);
    expect(updateCheckEnabled({ HUB_UPDATE_CHECK: 'off' })).toBe(false);
  });
});

describe('runUpdateCheck', () => {
  it('ends at the timeout when npm never answers and only records the attempt', async () => {
    const hang = (() => new Promise(() => {})) as unknown as typeof fetch;
    const started = Date.now();
    await runUpdateCheck({ env: {}, fetch: hang, timeoutMs: 100, now: () => NOW });
    expect(Date.now() - started).toBeLessThan(5000);
    expect(readUpdateFile()).toEqual({ attemptedAt: NOW.toISOString() });
  });

  it('does nothing with HUB_UPDATE_CHECK=off', async () => {
    const fetch = answer({ latest: '0.3.0' });
    await runUpdateCheck({ env: { HUB_UPDATE_CHECK: 'off' }, fetch });
    expect(fetch).not.toHaveBeenCalled();
    expect(existsSync(updateFilePath())).toBe(false);
  });
});

describe('startBackgroundCheck', () => {
  const child = () => Object.assign(new EventEmitter(), { unref: vi.fn() });
  const spawner = () => {
    const c = child();
    return { c, spawn: vi.fn(() => c) as unknown as typeof import('node:child_process').spawn };
  };
  const stale = { attemptedAt: new Date(NOW.getTime() - 7 * HOUR).toISOString() };

  it.each([['no attempt', {}], ['an attempt 7 hours old', stale]])('starts a hidden detached _update-check after %s', (_, file) => {
    const { c, spawn } = spawner();
    expect(startBackgroundCheck(file, { spawn, env: { PATH: 'x', ELECTRON_RUN_AS_NODE: '1' }, now: NOW, cli: '/lib/cli.js' })).toBe(true);
    expect(spawn).toHaveBeenCalledWith(process.execPath, ['/lib/cli.js', '_update-check'], {
      detached: true,
      stdio: 'ignore',
      windowsHide: true,
      env: { PATH: 'x' },
    });
    expect(c.unref).toHaveBeenCalled();
  });

  it('starts nothing within 6 hours of the last attempt or with HUB_UPDATE_CHECK=off', () => {
    const { spawn } = spawner();
    expect(startBackgroundCheck({ attemptedAt: new Date(NOW.getTime() - HOUR).toISOString() }, { spawn, env: {}, now: NOW })).toBe(false);
    expect(startBackgroundCheck(stale, { spawn, env: { HUB_UPDATE_CHECK: 'off' }, now: NOW })).toBe(false);
    expect(spawn).not.toHaveBeenCalled();
  });

  it('only logs when the process can not be started', () => {
    const spawn = vi.fn(() => {
      throw new Error('EMFILE');
    }) as unknown as typeof import('node:child_process').spawn;
    expect(startBackgroundCheck({}, { spawn, env: {}, now: NOW })).toBe(false);
    const { c, spawn: later } = spawner();
    startBackgroundCheck({}, { spawn: later, env: {}, now: NOW });
    c.emit('error', new Error('ENOENT'));
    expect(logText()).toContain('EMFILE');
    expect(logText()).toContain('ENOENT');
  });
});
