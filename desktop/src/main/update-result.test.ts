import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync } from 'node:fs';
import { lstat, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeCore } from '../../test/updater-fixtures.ts';
import type { UpdateFile } from '../core-api.ts';
import { isDownloadDir, LEFTOVER_AGE_MS, PENDING_MAX_AGE_MS, REMOVE_RETRY_MS, settleUpdate, type SettleDeps } from './update-result.ts';
import { createUpdater } from './updater.ts';

const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});
const tempDir = (name: string) => {
  const d = mkdtempSync(join(tmpdir(), `alweice-hub-test-${name}-`));
  dirs.push(d);
  return d;
};

const NOW = Date.parse('2026-12-06T12:00:00Z');
const ago = (ms: number) => new Date(NOW - ms).toISOString();

function setup(file: UpdateFile = {}, over: Partial<SettleDeps> = {}) {
  const tmp = tempDir('tmp');
  const core = fakeCore(file);
  const timers: { f: () => void; ms: number }[] = [];
  const logs: string[] = [];
  const deps: SettleDeps = {
    appVersion: '0.3.0',
    platform: process.platform,
    now: () => new Date(NOW),
    core,
    tmpDir: tmp,
    uid: process.getuid?.() ?? null,
    setTimeout: (f, ms) => timers.push({ f, ms }),
    log: (t) => logs.push(t),
    ...over,
  };
  const download = (name = 'alweice-hub-update-ab12') => {
    const d = join(tmp, name);
    mkdirSync(d);
    return d;
  };
  return { tmp, core, timers, logs, deps, download, settle: () => settleUpdate(deps) };
}

describe('settleUpdate', () => {
  it('counts a start at the pending version as success: no failure, pending cleared, download removed', async () => {
    const s = setup();
    const dir = s.download();
    s.core.writeUpdateFile({ pending: { version: '0.3.0', download: dir, startedAt: ago(60000) } });
    expect(s.settle()).toEqual({ failed: null });
    expect(s.core.data.pending).toBeNull();
    expect(s.core.data.failed ?? null).toBeNull();
    await vi.waitFor(() => expect(existsSync(dir)).toBe(false));
  });

  it('counts a start at another version as failure, records it with the log folder and still removes the download', async () => {
    const s = setup();
    const dir = s.download();
    s.core.writeUpdateFile({ pending: { version: '0.4.0', download: dir, startedAt: ago(60000) } });
    expect(s.settle()).toEqual({ failed: { version: '0.4.0', log: s.core.logDir } });
    expect(s.core.data.pending).toBeNull();
    expect(s.core.data.failed).toEqual({ log: s.core.logDir });
    await vi.waitFor(() => expect(existsSync(dir)).toBe(false));
  });

  it('only clears a pending more than an hour old', async () => {
    const s = setup();
    const dir = s.download();
    s.core.writeUpdateFile({ pending: { version: '0.4.0', download: dir, startedAt: ago(PENDING_MAX_AGE_MS + 1000) } });
    expect(s.settle()).toEqual({ failed: null });
    expect(s.core.data.pending).toBeNull();
    expect(s.core.data.failed ?? null).toBeNull();
    await vi.waitFor(() => expect(existsSync(dir)).toBe(false));
  });

  it('drops the last run\u2019s failure at the next start', () => {
    const s = setup({ failed: { log: '/logs' } });
    expect(s.settle()).toEqual({ failed: null });
    expect(s.core.data.failed).toBeNull();
  });

  it('keeps a failure through the run that found it, and Update clears it', async () => {
    const s = setup();
    s.core.writeUpdateFile({ pending: { version: '0.4.0', download: s.download(), startedAt: ago(1000) } });
    const { failed } = s.settle();
    const u = createUpdater({
      config: { baseUrl: 'http://127.0.0.1:7899/', publicKey: 'x', autoInstall: false },
      appVersion: '0.3.0',
      platform: 'win32',
      arch: 'x64',
      fetch: () => new Promise(() => {}),
      now: () => new Date(NOW),
      timers: { setTimeout: () => 0, clearTimeout: () => {}, setInterval: () => 0, clearInterval: () => {} },
      powerMonitor: { on: () => {}, off: () => {} },
      core: s.core,
      log: () => {},
      onChange: () => {},
      install: { tmpDir: s.tmp, env: {}, loginItemPort: async () => null },
      failed,
    });
    expect(u.state()).toEqual({ phase: 'failed', version: '0.4.0', log: s.core.logDir });
    expect(s.core.data.failed).toEqual({ log: s.core.logDir });
    u.start();
    expect(s.core.data.failed).toBeNull();
    expect(u.state()).toEqual({ phase: 'downloading', version: '0.4.0' });
    await u.stop();
  });

  it('removes nothing outside the temp folder or without the prefix', async () => {
    for (const bad of [tempDir('elsewhere'), 'other-name']) {
      const s = setup();
      const dir = bad === 'other-name' ? s.download('other-name') : bad;
      s.core.writeUpdateFile({ pending: { version: '0.3.0', download: dir, startedAt: ago(1000) } });
      s.settle();
      await new Promise((r) => setTimeout(r, 100));
      expect(existsSync(dir)).toBe(true);
      expect(s.logs.join('\n')).toContain('not removing');
    }
    expect(isDownloadDir(join(tmpdir(), 'alweice-hub-update-x', '..', '..', 'Windows'), tmpdir(), process.platform)).toBe(false);
    expect(isDownloadDir(join(tmpdir(), 'alweice-hub-update-'), tmpdir(), process.platform)).toBe(false);
    expect(isDownloadDir('C:\\USERS\\A\\TEMP\\alweice-hub-update-x', 'C:\\Users\\A\\Temp', 'win32')).toBe(process.platform === 'win32');
  });

  it('tries again a minute later when the download is busy, then gives up', async () => {
    const calls: string[] = [];
    const busy = Object.assign(new Error('EBUSY: resource busy or locked'), { code: 'EBUSY' });
    const s = setup({}, {
      fs: {
        rm: (async (p: string) => {
          calls.push(String(p));
          throw busy;
        }) as unknown as typeof rm,
        readdir: (async () => []) as unknown as typeof readdir,
        lstat,
      },
    });
    const dir = join(s.tmp, 'alweice-hub-update-ab12');
    s.core.writeUpdateFile({ pending: { version: '0.3.0', download: dir, startedAt: ago(1000) } });
    s.settle();
    await vi.waitFor(() => expect(s.timers).toHaveLength(1));
    expect(s.timers[0]!.ms).toBe(REMOVE_RETRY_MS);
    s.timers[0]!.f();
    await vi.waitFor(() => expect(calls).toEqual([dir, dir]));
    await vi.waitFor(() => expect(s.logs.join('\n')).toContain('EBUSY'));
    expect(s.timers).toHaveLength(1);
  });

  it('removes old download folders but not new ones or other names', async () => {
    const s = setup();
    const old = s.download('alweice-hub-update-old');
    const fresh = s.download('alweice-hub-update-new');
    const other = s.download('something-else');
    const past = (NOW - LEFTOVER_AGE_MS - 60000) / 1000;
    utimesSync(old, past, past);
    utimesSync(other, past, past);
    utimesSync(fresh, NOW / 1000, NOW / 1000);
    s.settle();
    await vi.waitFor(() => expect(existsSync(old)).toBe(false));
    expect(existsSync(fresh)).toBe(true);
    expect(existsSync(other)).toBe(true);
  });

  it("leaves another user's old folders alone on macOS and Linux", async () => {
    const s = setup({}, { platform: 'linux', uid: 999999 });
    const old = s.download('alweice-hub-update-old');
    const past = (NOW - LEFTOVER_AGE_MS - 60000) / 1000;
    utimesSync(old, past, past);
    s.settle();
    await new Promise((r) => setTimeout(r, 200));
    expect(existsSync(old)).toBe(true);
  });

  it('removes the .old app swap.sh may have left on macOS', async () => {
    const apps = tempDir('apps');
    const leftover = join(apps, '.Alweice Hub.app.old');
    mkdirSync(join(leftover, 'Contents'), { recursive: true });
    const s = setup({}, { platform: 'darwin', appPath: join(apps, 'Alweice Hub.app') });
    s.settle();
    await vi.waitFor(() => expect(existsSync(leftover)).toBe(false));
  });
});
