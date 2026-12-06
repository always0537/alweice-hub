import { generateKeyPairSync } from 'node:crypto';
import { describe, expect, it } from 'vitest';
import { buildPayload, signManifest } from '../../../core/src/update-manifest.ts';
import { BASE, fakeClock, fakeCore, files, HOUR, MANIFEST_URL, manifestText, PRIV, PUB, START } from '../../test/updater-fixtures.ts';
import type { UpdateFile } from '../core-api.ts';
import { checkDue, createUpdater, requestUpdate, updaterEnabled, type FetchLike, type UpdateEvent, type UpdaterDeps, type UpdaterState } from './updater.ts';

type Reply = { status?: number; body?: string } | 'hang' | 'error';

function setup(o: { version?: string; file?: UpdateFile; replies?: Reply[]; arch?: string } = {}) {
  const clock = fakeClock();
  const core = fakeCore(o.file);
  const replies = [...(o.replies ?? [])];
  const urls: string[] = [];
  const fetch: FetchLike = (url) => {
    urls.push(url);
    const r = replies.shift() ?? { status: 404, body: 'Not Found' };
    if (r === 'hang') return new Promise(() => {});
    if (r === 'error') return Promise.reject(new Error('getaddrinfo ENOTFOUND'));
    return Promise.resolve(new Response(r.body ?? '', { status: r.status ?? 200 }));
  };
  const resume: (() => void)[] = [];
  const powerMonitor = {
    on: (_: 'resume', f: () => void) => resume.push(f),
    off: (_: 'resume', f: () => void) => resume.splice(resume.indexOf(f), 1),
  };
  const logs: string[] = [];
  const changes: { state: UpdaterState; event?: UpdateEvent }[] = [];
  const deps: UpdaterDeps = {
    config: { baseUrl: BASE, publicKey: PUB, autoInstall: false },
    appVersion: o.version ?? '0.2.0',
    platform: 'win32',
    arch: o.arch ?? 'x64',
    fetch,
    now: clock.now,
    timers: clock.timers,
    powerMonitor,
    core,
    log: (t) => logs.push(t),
    onChange: (state, event) => changes.push({ state, ...(event ? { event } : {}) }),
    install: { tmpDir: '/nowhere', env: {}, loginItemPort: async () => null },
  };
  const updater = createUpdater(deps);
  const notices = () => changes.filter((c) => c.event).map((c) => c.event);
  return { clock, core, urls, replies, resume, logs, changes, notices, updater, deps, wake: () => resume.forEach((f) => f()) };
}

const ok = (version: string): Reply => ({ status: 200, body: manifestText(version) });

describe('updaterEnabled', () => {
  const config = { baseUrl: BASE, publicKey: PUB, autoInstall: false };

  it('runs only packaged, with a config and without HUB_UPDATE_CHECK=off', () => {
    expect(updaterEnabled(true, config, {})).toBe(true);
    expect(updaterEnabled(false, config, {})).toBe(false);
    expect(updaterEnabled(true, null, {})).toBe(false);
    expect(updaterEnabled(true, config, { HUB_UPDATE_CHECK: 'off' })).toBe(false);
  });
});

describe('checkDue', () => {
  const now = new Date(START);
  it('is due without an attempt, after 6 hours, and when the clock went back', () => {
    expect(checkDue(undefined, now)).toBe(true);
    expect(checkDue('garbage', now)).toBe(true);
    expect(checkDue(new Date(START - 6 * HOUR).toISOString(), now)).toBe(true);
    expect(checkDue(new Date(START - 5 * HOUR).toISOString(), now)).toBe(false);
    expect(checkDue(new Date(START + HOUR).toISOString(), now)).toBe(true);
  });
});

describe('the schedule', () => {
  it('checks 30 seconds after start even right after an attempt, with the last result already restored', async () => {
    const s = setup({ file: { attemptedAt: new Date(START - 60000).toISOString(), latest: '0.3.0' }, replies: [ok('0.3.0')] });
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.3.0' });
    await s.clock.advance(29000);
    expect(s.urls).toEqual([]);
    await s.clock.advance(1000);
    expect(s.urls).toEqual([MANIFEST_URL]);
  });

  it('does not restore a latest that is not newer', () => {
    expect(setup({ file: { latest: '0.2.0' } }).updater.state()).toEqual({ phase: 'idle' });
  });

  it('checks again within 6 hours 10 minutes, and once', async () => {
    const s = setup({ replies: [ok('0.2.0'), ok('0.2.0'), ok('0.2.0')] });
    await s.clock.advance(30000);
    expect(s.urls).toHaveLength(1);
    await s.clock.advance(6 * HOUR - 60000);
    expect(s.urls).toHaveLength(1);
    await s.clock.advance(11 * 60000);
    expect(s.urls).toHaveLength(2);
    await s.clock.advance(HOUR);
    expect(s.urls).toHaveLength(2);
  });

  it('checks at the next look after three days asleep', async () => {
    const s = setup({ replies: [ok('0.2.0'), ok('0.2.0')] });
    await s.clock.advance(30000);
    s.clock.jump(3 * 24 * HOUR);
    await s.clock.advance(10 * 60000);
    expect(s.urls).toHaveLength(2);
  });

  it('records every attempt, and a success with the version found', async () => {
    const s = setup({ replies: ['error', ok('0.2.0')] });
    await s.clock.advance(30000);
    expect(s.core.data).toEqual({ attemptedAt: '2026-12-06T00:00:30.000Z' });
    await s.clock.advance(6 * HOUR);
    expect(s.core.data.checkedAt).toBe(s.core.data.attemptedAt);
    expect(s.core.data.latest).toBe('0.2.0');
  });

  it('on wake checks at once when the last attempt is over 6 hours old, and once more 5 minutes after a failure', async () => {
    const s = setup({ replies: [ok('0.2.0'), 'error', ok('0.2.0')] });
    await s.clock.advance(30000);
    s.clock.jump(7 * HOUR);
    s.wake();
    await s.clock.flush();
    expect(s.urls).toHaveLength(2);
    await s.clock.advance(4 * 60000);
    expect(s.urls).toHaveLength(2);
    await s.clock.advance(60000);
    expect(s.urls).toHaveLength(3);
  });

  it('retries once after failed wake checks, however often the machine woke', async () => {
    const s = setup({ replies: [ok('0.2.0'), 'error', 'error', ok('0.2.0'), ok('0.2.0')] });
    await s.clock.advance(30000);
    s.clock.jump(7 * HOUR);
    s.wake();
    await s.clock.flush();
    s.clock.jump(7 * HOUR);
    s.wake();
    await s.clock.flush();
    expect(s.urls).toHaveLength(3);
    await s.clock.advance(5 * 60000);
    expect(s.urls).toHaveLength(4);
    await s.clock.advance(5 * 60000);
    expect(s.urls).toHaveLength(4);
  });

  it('does not check on wake within 6 hours of the last attempt', async () => {
    const s = setup({ replies: [ok('0.2.0')] });
    await s.clock.advance(30000);
    s.clock.jump(HOUR);
    s.wake();
    await s.clock.flush();
    expect(s.urls).toHaveLength(1);
  });

  it('stops every timer and the wake listener', async () => {
    const s = setup({ replies: [ok('0.2.0')] });
    s.updater.stop();
    expect(s.clock.pending()).toBe(0);
    expect(s.resume).toHaveLength(0);
    await s.clock.advance(24 * HOUR);
    expect(s.urls).toEqual([]);
  });
});

describe('a check', () => {
  it('finds nothing new for the same or an older version', async () => {
    for (const v of ['0.2.0', '0.1.9']) {
      const s = setup({ replies: [ok(v)] });
      expect(await s.updater.check()).toBe(true);
      expect(s.updater.state()).toEqual({ phase: 'idle' });
      expect(s.notices()).toEqual([]);
    }
  });

  it('finds a newer version and says so once', async () => {
    const s = setup({ replies: [ok('0.3.0')] });
    expect(await s.updater.check()).toBe(true);
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.3.0' });
    expect(s.notices()).toEqual([{ notify: 'available', version: '0.3.0' }]);
    expect(s.core.data.notified).toBe('0.3.0');
  });

  it('fails, only in the log, on a bad manifest, a wrong status, a timeout or no installer for this machine', async () => {
    const other = generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' }) as string;
    const cases: { reply: Reply; arch?: string; log: string }[] = [
      { reply: { status: 200, body: manifestText('0.3.0', { drop: 'win-x64' }) }, log: 'files.win-x64 is missing' },
      { reply: { status: 200, body: manifestText('0.3.0', { key: other }) }, log: 'signature does not match' },
      { reply: { status: 404, body: 'Not Found' }, log: 'answered 404' },
      { reply: 'error', log: 'ENOTFOUND' },
      { reply: ok('0.3.0'), arch: 'ia32', log: 'no installer for win32-ia32' },
    ];
    for (const c of cases) {
      const s = setup({ replies: [c.reply], ...(c.arch ? { arch: c.arch } : {}) });
      expect(await s.updater.check()).toBe(false);
      expect(s.updater.state()).toEqual({ phase: 'idle' });
      expect(s.changes).toEqual([]);
      expect(s.logs.join('\n')).toContain(c.log);
      expect(s.core.data.checkedAt).toBeUndefined();
    }
  });

  it('refuses schema 2 even when signed', async () => {
    const payload = buildPayload('0.3.0', files('0.3.0')).replace('"schema":1', '"schema":2');
    const s = setup({ replies: [{ status: 200, body: JSON.stringify(signManifest(payload, PRIV)) }] });
    expect(await s.updater.check()).toBe(false);
    expect(s.logs.join('\n')).toContain('schema 2 is not 1');
  });

  it('refuses a manifest over 64 KB before reading all of it', async () => {
    const s = setup({ replies: [{ status: 200, body: 'x'.repeat(64 * 1024 + 1) }] });
    expect(await s.updater.check()).toBe(false);
    expect(s.logs.join(' ')).toContain('larger than 65536 bytes');
  });

  it('gives up after 30 seconds without an answer', async () => {
    const s = setup({ replies: ['hang'] });
    const result = s.updater.check();
    await s.clock.advance(30000);
    expect(await result).toBe(false);
    expect(s.logs.join('\n')).toContain('no answer within 30 s');
  });

  it('keeps an available version through a failed check and drops it when a check finds nothing newer', async () => {
    const s = setup({ replies: [ok('0.3.0'), 'error', ok('0.2.0')] });
    await s.updater.check();
    await s.updater.check();
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.3.0' });
    await s.updater.check();
    expect(s.updater.state()).toEqual({ phase: 'idle' });
  });

  it('runs one check at a time', async () => {
    const s = setup({ replies: [ok('0.3.0')] });
    await Promise.all([s.updater.check(), s.updater.check()]);
    expect(s.urls).toHaveLength(1);
  });
});

describe('a failed update and the checks after it', () => {
  const failedOf = (version: string) => ({ phase: 'failed', version, log: '/data/logs' });
  const make = (replies: Reply[], file: UpdateFile = {}) => {
    const s = setup({ replies, file });
    const changes: { state: UpdaterState; event?: UpdateEvent }[] = [];
    const u = createUpdater({ ...s.deps, onChange: (state, event) => changes.push({ state, ...(event ? { event } : {}) }), failed: { version: '0.3.0', log: '/data/logs' } });
    return { s, u, notices: () => changes.filter((c) => c.event).map((c) => c.event) };
  };

  it('keeps the failure, without a notification, when a check finds the same version', async () => {
    const { u, notices } = make([ok('0.3.0')], { notified: '0.3.0' });
    expect(u.state()).toEqual(failedOf('0.3.0'));
    await u.check();
    expect(u.state()).toEqual(failedOf('0.3.0'));
    expect(notices()).toEqual([]);
    await u.stop();
  });

  it('gives way to a version newer than the one that failed, with its notification', async () => {
    const { s, u, notices } = make([ok('0.4.0'), ok('0.4.0')], { notified: '0.3.0' });
    await u.check();
    expect(u.state()).toEqual({ phase: 'available', version: '0.4.0' });
    expect(notices()).toEqual([{ notify: 'available', version: '0.4.0' }]);
    expect(s.core.data.notified).toBe('0.4.0');
    await u.check();
    expect(notices()).toHaveLength(1);
    await u.stop();
  });

  it('goes back to idle when a check finds nothing newer than this app, as when the release was pulled', async () => {
    const { u, notices } = make([ok('0.2.0')]);
    await u.check();
    expect(u.state()).toEqual({ phase: 'idle' });
    expect(notices()).toEqual([]);
    await u.stop();
  });

  it('keeps the failure when the check itself fails', async () => {
    const { u } = make(['error', { status: 200, body: 'not a manifest' }]);
    await u.check();
    expect(u.state()).toEqual(failedOf('0.3.0'));
    await u.check();
    expect(u.state()).toEqual(failedOf('0.3.0'));
    await u.stop();
  });
});

describe('the notification for a new version', () => {
  it('comes once for the same version over two checks', async () => {
    const s = setup({ replies: [ok('0.3.0'), ok('0.3.0')] });
    await s.updater.check();
    await s.updater.check();
    expect(s.notices()).toEqual([{ notify: 'available', version: '0.3.0' }]);
  });

  it('does not come again after a restart once that version was notified', async () => {
    const s = setup({ file: { notified: '0.3.0', latest: '0.3.0' }, replies: [ok('0.3.0')] });
    await s.clock.advance(30000);
    expect(s.notices()).toEqual([]);
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.3.0' });
  });

  it('comes again for a newer version', async () => {
    const s = setup({ file: { notified: '0.3.0' }, replies: [ok('0.3.0'), ok('0.4.0')] });
    await s.updater.check();
    expect(s.notices()).toEqual([]);
    await s.updater.check();
    expect(s.notices()).toEqual([{ notify: 'available', version: '0.4.0' }]);
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.4.0' });
  });

  it('comes for a version restored from update.json that was never notified', async () => {
    const s = setup({ file: { latest: '0.3.0' }, replies: [ok('0.3.0'), ok('0.3.0')] });
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.3.0' });
    await s.updater.check();
    await s.updater.check();
    expect(s.notices()).toEqual([{ notify: 'available', version: '0.3.0' }]);
  });

  it('comes when the record of what was notified is not a version', async () => {
    const s = setup({ file: { notified: 'junk' }, replies: [ok('0.3.0')] });
    await s.updater.check();
    expect(s.notices()).toEqual([{ notify: 'available', version: '0.3.0' }]);
  });
});

describe('requestUpdate', () => {
  it('starts only when a version is available or the last try failed', () => {
    const calls: string[] = [];
    const u = (state: UpdaterState) => ({ state: () => state, start: () => calls.push(state.phase) });
    expect(requestUpdate(u({ phase: 'idle' }))).toBe(false);
    expect(requestUpdate(u({ phase: 'downloading', version: '0.3.0' }))).toBe(false);
    expect(requestUpdate(u({ phase: 'available', version: '0.3.0' }))).toBe(true);
    expect(requestUpdate(u({ phase: 'failed', version: '0.3.0', log: '/l' }))).toBe(true);
    expect(requestUpdate(null)).toBe(false);
    expect(calls).toEqual(['available', 'failed']);
  });
});
