import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { installerName } from '../../../core/src/update-manifest.ts';
import { BASE, fakeClock, FakeChild, fakeCore, MANIFEST_URL, manifestFor, PUB } from '../../test/updater-fixtures.ts';
import type { UpdateFile } from '../core-api.ts';
import type { SpawnLike } from './update-install.ts';
import { createUpdater, INSTALLER_TIMEOUT_MS, PORT_TIMEOUT_MS, UNPACK_TIMEOUT_MS, type FetchLike, type UpdateEvent, type UpdaterState } from './updater.ts';

const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});
const tempDir = (name: string) => {
  const d = mkdtempSync(join(tmpdir(), `alweice-hub-test-${name}-`));
  dirs.push(d);
  return d;
};

const BYTES = Buffer.from('the new Setup');

type Body = 'ok' | 'other' | 'longer' | 'drop' | 'stall';

function body(kind: Body): Response {
  const chunks = kind === 'ok' ? [BYTES] : kind === 'other' ? [Buffer.from('not the Setup')] : kind === 'longer' ? [BYTES, BYTES] : [BYTES.subarray(0, 4)];
  let i = 0;
  return new Response(
    new ReadableStream<Uint8Array>({
      pull(c) {
        if (i < chunks.length) c.enqueue(chunks[i++]!);
        else if (kind === 'drop') c.error(new Error('connection reset'));
        else if (kind === 'stall') return new Promise(() => {});
        else c.close();
      },
    }),
  );
}

function setup(o: { platform?: NodeJS.Platform; arch?: string; body?: Body; file?: UpdateFile; autoInstall?: boolean; manifest?: string; appPath?: string; portError?: boolean; portHangs?: boolean; showThrows?: boolean; extractHangs?: boolean } = {}) {
  const platform = o.platform ?? 'win32';
  const arch = o.arch ?? 'x64';
  const clock = fakeClock();
  const order: string[] = [];
  const core = fakeCore({ latest: '0.3.0', ...o.file });
  const write = core.writeUpdateFile;
  core.writeUpdateFile = (patch) => {
    order.push(`write ${Object.keys(patch).join(',')}`);
    return write(patch);
  };
  core.logDir = tempDir('logs');
  const tmp = tempDir('tmp');
  const urls: string[] = [];
  const fetch: FetchLike = async (url) => {
    urls.push(url);
    if (url === MANIFEST_URL) return new Response(o.manifest ?? manifestFor('0.3.0', BYTES));
    return body(o.body ?? 'ok');
  };
  const spawned: { command: string; args: string[]; options: Parameters<SpawnLike>[2]; child: FakeChild; files: string[] }[] = [];
  const spawn: SpawnLike = (command, args, options) => {
    order.push('spawn');
    const child = new FakeChild();
    spawned.push({ command, args, options, child, files: readdirSync(tmp).flatMap((d) => readdirSync(join(tmp, d)).map((f) => join(d, f))) });
    return child as never;
  };
  const extracted: string[] = [];
  const signals: AbortSignal[] = [];
  const quits: number[] = [];
  const swapScript = join(tempDir('resources'), 'swap.sh');
  writeFileSync(swapScript, 'echo swap');
  const changes: { state: UpdaterState; event?: UpdateEvent }[] = [];
  const logs: string[] = [];
  const updater = createUpdater({
    config: { baseUrl: BASE, publicKey: PUB, autoInstall: o.autoInstall ?? false },
    appVersion: '0.2.0',
    platform,
    arch,
    fetch,
    now: clock.now,
    timers: clock.timers,
    powerMonitor: { on: () => {}, off: () => {} },
    core,
    log: (t) => logs.push(t),
    onChange: (state, event) => {
      changes.push({ state, ...(event ? { event } : {}) });
      if (o.showThrows && state.phase === 'failed') throw new Error('the tray is gone');
    },
    install: {
      tmpDir: tmp,
      env: { PATH: '/bin', ELECTRON_RUN_AS_NODE: '1', ALWEICE_HUB_LAUNCHER: '1' },
      loginItemPort: async () => {
        order.push('port');
        if (o.portError) throw new Error('reg query failed');
        if (o.portHangs) return new Promise(() => {});
        return 7801;
      },
      spawn,
      extract: (file, dir, x) => {
        extracted.push(`${file} -> ${dir}`);
        signals.push(x.signal);
        return o.extractHangs ? new Promise(() => {}) : Promise.resolve();
      },
      mac: { appPath: o.appPath ?? '/Users/a/Applications/Alweice Hub.app', home: '/Users/a', pid: 4321, swapScript, quit: () => void quits.push(1) },
    },
  });
  const notices = () => changes.filter((c) => c.event).map((c) => c.event);
  const downloads = () => urls.filter((u) => u.includes('/download/v'));
  const leftovers = () => readdirSync(tmp);
  return { clock, core, order, urls, spawned, extracted, signals, quits, changes, logs, updater, notices, downloads, leftovers, tmp };
}

type S = ReturnType<typeof setup>;
const settled = (s: S) => vi.waitFor(() => expect(s.updater.state().phase).not.toBe('downloading'));
const started = (s: S) => vi.waitFor(() => expect(s.spawned).toHaveLength(1));

function expectFailed(s: S, why: RegExp) {
  expect(s.updater.state()).toEqual({ phase: 'failed', version: '0.3.0', log: s.core.logDir });
  expect(s.notices()).toEqual([{ notify: 'failed', version: '0.3.0' }]);
  expect(s.core.data.failed).toEqual({ log: s.core.logDir });
  expect(s.core.data.pending ?? null).toBeNull();
  expect(s.logs.join('\n')).toMatch(why);
}

describe('an update on Windows', () => {
  it('downloads Setup, writes pending, then starts it detached with the login item port and its log', async () => {
    const s = setup();
    s.updater.start();
    expect(s.updater.state()).toEqual({ phase: 'downloading', version: '0.3.0' });
    await started(s);
    const name = installerName('0.3.0', 'win-x64');
    expect(s.downloads()).toEqual([`${BASE}download/v0.3.0/${name}`]);
    const [run] = s.spawned;
    const dir = s.core.data.pending!.download;
    expect(dir.startsWith(join(s.tmp, 'alweice-hub-update-'))).toBe(true);
    expect(run!.command).toBe(join(dir, name));
    expect(readFileSync(run!.command)).toEqual(BYTES);
    expect(run!.args).toEqual(['/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', `/LOG=${join(s.core.logDir, 'update-setup.log')}`, '/PORT=7801']);
    expect(run!.options).toMatchObject({ detached: true, env: { PATH: '/bin' } });
    expect(run!.options!.env).not.toHaveProperty('ELECTRON_RUN_AS_NODE');
    expect(s.core.data.pending).toEqual({ version: '0.3.0', download: dir, startedAt: s.clock.now().toISOString() });
    // pending is written first, right before the installer starts
    expect(s.order.slice(-2)).toEqual(['write pending', 'spawn']);
    expect(readFileSync(join(s.core.logDir, 'update.log'), 'utf8')).toContain(`starting ${run!.command} /SILENT`);
    expect(s.updater.state()).toEqual({ phase: 'downloading', version: '0.3.0' });
  });

  it('clears an earlier failure when Update is chosen', async () => {
    const s = setup({ file: { failed: { log: '/old' } } });
    s.updater.start();
    expect(s.core.data.failed).toBeNull();
    await started(s);
  });

  it('starts one download however often Update is chosen', async () => {
    const s = setup();
    s.updater.start();
    s.updater.start();
    await started(s);
    s.updater.start();
    expect(s.downloads()).toHaveLength(1);
    expect(s.spawned).toHaveLength(1);
  });

  for (const [kind, why] of [
    ['other', /SHA-256/],
    ['longer', /larger than/],
    ['drop', /connection reset/],
  ] as const) {
    it(`fails without starting anything and removes the download: ${kind}`, async () => {
      const s = setup({ body: kind });
      s.updater.start();
      await settled(s);
      expectFailed(s, why);
      expect(s.spawned).toEqual([]);
      expect(s.order).not.toContain('write pending');
      await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
    });
  }

  it("fails rather than drop the login item's port when it can't be read", async () => {
    const s = setup({ portError: true });
    s.updater.start();
    await settled(s);
    expectFailed(s, /reg query failed/);
    expect(s.spawned).toEqual([]);
    await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
  });

  it('still records the failure and removes the download when showing it throws', async () => {
    const s = setup({ body: 'other', showThrows: true });
    s.updater.start();
    await settled(s);
    expect(s.core.data.failed).toEqual({ log: s.core.logDir });
    expect(s.logs.join(' ')).toContain('the tray is gone');
    await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
  });

  it('fails when the manifest gives another size', async () => {
    const s = setup({ manifest: manifestFor('0.3.0', BYTES, { size: BYTES.length + 1 }) });
    s.updater.start();
    await settled(s);
    expectFailed(s, /13 bytes/);
    expect(s.spawned).toEqual([]);
  });

  it('fails after 60 seconds without data', async () => {
    const s = setup({ body: 'stall' });
    s.updater.start();
    await vi.waitFor(() => expect(s.downloads()).toHaveLength(1));
    await s.clock.flush();
    await s.clock.advance(60000);
    await settled(s);
    expectFailed(s, /no data for 60 s/);
    await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
  });

  it('fails when Setup ends with an error while the app runs, and Update works again', async () => {
    const s = setup();
    s.updater.start();
    await started(s);
    s.spawned[0]!.child.emit('exit', 5, null);
    await settled(s);
    expectFailed(s, /ended with 5/);
    await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
    s.updater.start();
    await vi.waitFor(() => expect(s.spawned).toHaveLength(2));
  });

  it('fails when Setup ends with 0 but never quit the app', async () => {
    const s = setup();
    s.updater.start();
    await started(s);
    s.spawned[0]!.child.emit('exit', 0, null);
    await settled(s);
    expectFailed(s, /without quitting the app/);
  });

  it('fails when the app is still running 10 minutes after Setup started', async () => {
    const s = setup();
    s.updater.start();
    await started(s);
    await s.clock.advance(INSTALLER_TIMEOUT_MS - 1000);
    expect(s.updater.state().phase).toBe('downloading');
    await s.clock.advance(1000);
    await settled(s);
    expectFailed(s, /within 10 minutes/);
  });

  it('starts no second Setup while the one that timed out still runs', async () => {
    const s = setup();
    s.updater.start();
    await started(s);
    await s.clock.advance(INSTALLER_TIMEOUT_MS);
    await settled(s);
    expect(s.updater.state().phase).toBe('failed');
    expect(s.notices()).toHaveLength(1);
    // The installer still runs from the download folder
    expect(s.leftovers()).toHaveLength(1);
    s.updater.start();
    await s.clock.flush();
    expect(s.spawned).toHaveLength(1);
    expect(s.downloads()).toHaveLength(1);
    expect(s.logs.join(' ')).toContain('the last installer still runs');
    // Shown, not only logged: the window line and a notification say why nothing started
    expect(s.updater.state()).toEqual({ phase: 'failed', version: '0.3.0', log: s.core.logDir, reason: 'installerRunning' });
    expect(s.notices()).toEqual([
      { notify: 'failed', version: '0.3.0' },
      { notify: 'failed', version: '0.3.0' },
    ]);
    s.spawned[0]!.child.end(1);
    expect(s.updater.state()).toEqual({ phase: 'failed', version: '0.3.0', log: s.core.logDir });
    s.updater.start();
    await vi.waitFor(() => expect(s.spawned).toHaveLength(2));
  });

  it('fails when Setup can not be started', async () => {
    const s = setup();
    s.updater.start();
    await started(s);
    s.spawned[0]!.child.emit('error', new Error('spawn EACCES'));
    await settled(s);
    expectFailed(s, /EACCES/);
  });
});

describe('quitting during an update', () => {
  it('stops the download, removes it and leaves no pending or failure', async () => {
    const s = setup({ body: 'stall' });
    s.updater.start();
    await vi.waitFor(() => expect(s.downloads()).toHaveLength(1));
    await s.updater.stop();
    expect(s.leftovers()).toEqual([]);
    expect(s.core.data.pending ?? null).toBeNull();
    expect(s.core.data.failed ?? null).toBeNull();
    expect(s.notices()).toEqual([]);
  });

  it('once Setup runs, is what Setup asked for: nothing is removed or marked failed', async () => {
    const s = setup();
    s.updater.start();
    await started(s);
    await s.updater.stop();
    s.spawned[0]!.child.emit('exit', 0, null);
    await s.clock.advance(INSTALLER_TIMEOUT_MS);
    expect(s.leftovers()).toHaveLength(1);
    expect(s.core.data.pending?.version).toBe('0.3.0');
    expect(s.core.data.failed ?? null).toBeNull();
    expect(s.notices()).toEqual([]);
  });
});

describe('quitting while the tar.gz is unpacked', () => {
  it('stops tar at once and removes the download', async () => {
    const s = setup({ platform: 'linux', extractHangs: true });
    s.updater.start();
    await vi.waitFor(() => expect(s.extracted).toHaveLength(1));
    await s.updater.stop();
    expect(s.signals[0]!.aborted).toBe(true);
    expect(s.leftovers()).toEqual([]);
    expect(s.spawned).toEqual([]);
    expect(s.core.data.failed ?? null).toBeNull();
  });
});

describe('steps that hang between the download and the installer', () => {
  it('fails after 10 seconds reading the login item', async () => {
    const s = setup({ portHangs: true });
    s.updater.start();
    await vi.waitFor(() => expect(s.downloads()).toHaveLength(1));
    await vi.waitFor(() => expect(s.order).toContain('port'));
    await s.clock.advance(PORT_TIMEOUT_MS - 1000);
    expect(s.updater.state().phase).toBe('downloading');
    await s.clock.advance(1000);
    await settled(s);
    expectFailed(s, /reading the login item: no answer within 10 s/);
    expect(s.spawned).toEqual([]);
    await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
  });

  it('fails after 2 minutes unpacking the tar.gz, and stops tar', async () => {
    const s = setup({ platform: 'linux', extractHangs: true });
    s.updater.start();
    await vi.waitFor(() => expect(s.extracted).toHaveLength(1));
    await s.clock.advance(UNPACK_TIMEOUT_MS - 1000);
    expect(s.updater.state().phase).toBe('downloading');
    await s.clock.advance(1000);
    await settled(s);
    expectFailed(s, /unpacking alweice-hub-0.3.0-linux-x64.tar.gz: no answer within 120 s/);
    expect(s.signals[0]!.aborted).toBe(true);
    expect(s.spawned).toEqual([]);
    await vi.waitFor(() => expect(s.leftovers()).toEqual([]));
  });
});

describe('an update on Linux', () => {
  it("unpacks the tar.gz next to it and runs the new install.sh with /bin/sh and the login item's port", async () => {
    const s = setup({ platform: 'linux' });
    s.updater.start();
    await started(s);
    const dir = s.core.data.pending!.download;
    const name = installerName('0.3.0', 'linux-x64');
    expect(s.extracted).toEqual([`${join(dir, name)} -> ${dir}`]);
    expect(s.spawned[0]!.command).toBe('/bin/sh');
    expect(s.spawned[0]!.args).toEqual([join(dir, 'alweice-hub-0.3.0-linux-x64', 'install.sh'), '--port', '7801']);
    expect(s.spawned[0]!.options).toMatchObject({ detached: true });
  });
});

describe('autoInstall in a test build', () => {
  it('starts the update as soon as a check finds a newer version', async () => {
    const s = setup({ autoInstall: true, file: { latest: null } });
    await s.updater.check();
    await started(s);
  });

  it('does nothing without it', async () => {
    const s = setup({ file: { latest: null } });
    await s.updater.check();
    expect(s.updater.state()).toEqual({ phase: 'available', version: '0.3.0' });
    expect(s.downloads()).toEqual([]);
  });
});

describe('an update on macOS', () => {
  it('copies swap.sh next to the dmg, writes pending, starts it detached and quits once it has started', async () => {
    const s = setup({ platform: 'darwin', arch: 'arm64' });
    s.updater.start();
    await started(s);
    const dir = s.core.data.pending!.download;
    const dmg = join(dir, installerName('0.3.0', 'mac-arm64'));
    expect(s.spawned[0]!.command).toBe('/bin/sh');
    expect(s.spawned[0]!.args).toEqual([join(dir, 'swap.sh'), '/Users/a/Applications/Alweice Hub.app', dmg, '4321', '--port', '7801']);
    expect(s.spawned[0]!.files.sort()).toEqual([join(basename(dir), basename(dmg)), join(basename(dir), 'swap.sh')].sort());
    expect(s.spawned[0]!.options).toMatchObject({ detached: true });
    expect(s.order.slice(-2)).toEqual(['write pending', 'spawn']);
    expect(s.quits).toEqual([]);
    s.spawned[0]!.child.emit('spawn');
    expect(s.quits).toEqual([1]);
  });

  it('does not quit when swap.sh fails to start, and marks the update failed', async () => {
    const s = setup({ platform: 'darwin', arch: 'arm64' });
    s.updater.start();
    await started(s);
    s.spawned[0]!.child.emit('error', new Error('spawn /bin/sh EAGAIN'));
    await settled(s);
    expectFailed(s, /EAGAIN/);
    expect(s.quits).toEqual([]);
  });

  it('replaces nothing when the app is not in an Applications folder', async () => {
    const s = setup({ platform: 'darwin', arch: 'arm64', appPath: '/Users/a/Downloads/Alweice Hub.app' });
    s.updater.start();
    await settled(s);
    expectFailed(s, /is not in .Applications/);
    expect(s.downloads()).toEqual([]);
    expect(s.spawned).toEqual([]);
    expect(s.quits).toEqual([]);
  });
});
