import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { freePort, Procs, until } from '../test/helpers.ts';
import { desktopMain, type DesktopRuntime } from './desktop-commands.ts';
import { probe } from './probe.ts';
import { alive, kill } from './proc.ts';

// Only `run` reaches runServer, which would otherwise serve inside the test worker
const runServer = vi.hoisted(() => vi.fn(async (_port: number, _opts?: { updateCheck?: boolean }) => 0));
vi.mock('./commands.ts', async (importOriginal) => ({ ...(await importOriginal<typeof import('./commands.ts')>()), runServer }));

const FAKE_APP = fileURLToPath(new URL('../test/fake-desktop-app.mjs', import.meta.url));
const procs = new Procs();
const dirs: string[] = [];

function readJson(file: string): { pid?: number | null } | null {
  try {
    return JSON.parse(readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

afterEach(() => {
  // The commands start the fake app detached; it and its core are found through their files
  for (const dir of dirs.splice(0)) {
    for (const f of ['desktop.json', 'core.json']) {
      const pid = readJson(join(dir, f))?.pid;
      if (pid) kill(pid);
    }
  }
  procs.killAll();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

/** A user of the desktop app with their own data folder, running the fake app on node */
async function user(env: NodeJS.ProcessEnv = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'alweice-hub-test-desktop-'));
  dirs.push(dir);
  const defaultPort = await freePort();
  const rt: DesktopRuntime = { execPath: process.execPath, execArgs: [FAKE_APP], platform: process.platform, env: { ...process.env, HUB_DATA_DIR: dir, ...env } };
  const deps = { noDesktop: async () => false, defaultPort };
  return {
    dir,
    defaultPort,
    app: () => readJson(join(dir, 'desktop.json'))?.pid ?? null,
    core: () => readJson(join(dir, 'core.json'))?.pid ?? null,
    async run(argv: string[], d: Partial<typeof deps> = {}) {
      vi.stubEnv('HUB_DATA_DIR', dir);
      const out = vi.spyOn(console, 'log').mockImplementation(() => {});
      const err = vi.spyOn(console, 'error').mockImplementation(() => {});
      try {
        const code = await desktopMain(argv, rt, { ...deps, ...d });
        return { code, out: out.mock.calls.flat().join('\n'), err: err.mock.calls.flat().join('\n') };
      } finally {
        out.mockRestore();
        err.mockRestore();
      }
    },
  };
}

const json = async (u: Awaited<ReturnType<typeof user>>) => JSON.parse((await u.run(['status', '--json'])).out);

describe('the desktop copy of alweice-hub', () => {
  it('prints status --json on one line with the desktop field exactly as the installers match it', async () => {
    const u = await user();
    const port = await freePort();
    // The installers match this text without a JSON parser; changing the format breaks updates
    const check = (out: string, running: boolean) => {
      expect(out).not.toContain('\n');
      expect(out).toBe(JSON.stringify(JSON.parse(out)));
      expect(out).toContain(`"desktop":{"running":${running}}`);
    };
    check((await u.run(['status', '--json'])).out, false);
    expect((await u.run(['start', '--port', String(port)])).code).toBe(0);
    check((await u.run(['status', '--json'])).out, true);
  }, 40000);

  it('starts the app, and a second start leaves it be', async () => {
    const u = await user();
    const port = await freePort();
    const first = await u.run(['start', '--port', String(port)]);
    expect(first.code, first.err).toBe(0);
    const s = await json(u);
    expect(s).toMatchObject({ state: 'running', port, manager: 'desktop', desktop: { running: true }, linger: null, launcher: null });
    const pid = u.app();
    expect(alive(pid!)).toBe(true);

    expect((await u.run(['start', '--port', String(port)])).code).toBe(0);
    expect(u.app()).toBe(pid);
    expect(alive(pid!)).toBe(true);
    expect((await json(u)).pid).toBe(s.pid);
  }, 40000);

  it('finds the app on the port its core moved to and leaves the default port alone', async () => {
    const u = await user();
    const a = u.defaultPort;
    const b = await freePort();
    const other = procs.spawn(process.execPath, ['-e', `require('http').createServer((q, s) => s.end('{}')).listen(${a}, '127.0.0.1')`], process.env);
    expect(await until(async () => (await probe(a)).state === 'foreign', 10000)).toBe(true);
    expect((await u.run(['start', '--port', String(b)])).code).toBe(0);
    expect(await json(u)).toMatchObject({ port: b, state: 'running' });
    const [app, core] = [u.app()!, u.core()!];

    const r = await u.run(['stop']);
    expect(r.code, r.err).toBe(0);
    expect(alive(app)).toBe(false);
    expect(await until(() => !alive(core), 2000)).toBe(true);
    expect(alive(other.pid!)).toBe(true);
    expect((await probe(a)).state).toBe('foreign');
  }, 40000);

  it('stops the app when it quits normally', async () => {
    const u = await user();
    const port = await freePort();
    expect((await u.run(['start', '--port', String(port)])).code).toBe(0);
    const [app, core] = [u.app()!, u.core()!];
    const started = Date.now();
    const r = await u.run(['stop']);
    expect(r).toMatchObject({ code: 0, out: 'Stopped.' });
    expect(Date.now() - started).toBeLessThan(8000);
    expect(alive(app)).toBe(false);
    expect(await until(() => !alive(core), 2000)).toBe(true);
    expect(await probe(port)).toEqual({ state: 'stopped' });
  }, 30000);

  it('ends an app that ignores --quit, and its core', async () => {
    const u = await user({ FAKE_APP_IGNORE_QUIT: '1' });
    const port = await freePort();
    expect((await u.run(['start', '--port', String(port)])).code).toBe(0);
    const [app, core] = [u.app()!, u.core()!];
    const started = Date.now();
    const r = await u.run(['stop']);
    const took = Date.now() - started;
    console.info(`desktop stop of a hung app took ${took} ms`);
    expect(r).toMatchObject({ code: 0, out: 'Stopped (forced).' });
    expect(took).toBeGreaterThanOrEqual(8000);
    expect(took).toBeLessThan(20000);
    expect(alive(app)).toBe(false);
    expect(await until(() => !alive(core), 2000)).toBe(true);
    expect(await probe(port)).toEqual({ state: 'stopped' });
  }, 40000);

  it('does not end a process that took over the recorded pid', async () => {
    const u = await user();
    const other = procs.spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], process.env);
    const hourAgo = new Date(Date.now() - 3600_000).toISOString();
    writeFileSync(join(u.dir, 'desktop.json'), JSON.stringify({ app: FAKE_APP, pid: other.pid, startedAt: hourAgo, port: null, windowOpen: false }));
    const r = await u.run(['stop']);
    expect(r.code, r.err).toBe(0);
    expect(alive(other.pid!)).toBe(true);
  }, 30000);

  it('fails with a pointer to the desktop when the app does not come up', async () => {
    const u = await user({ FAKE_APP_NO_START: '1' });
    const r = await u.run(['start', '--port', String(await freePort())]);
    expect(r.code).toBe(1);
    expect(r.err).toContain('Log in to the desktop first');
    expect(r.err).toContain('hub.log');
  }, 45000);

  it('fails at once without a desktop and starts nothing', async () => {
    const u = await user();
    const r = await u.run(['start', '--port', String(await freePort())], { noDesktop: async () => true });
    expect(r.code).toBe(1);
    expect(r.err).toContain('Alweice Hub runs as a desktop app. Log in to the desktop first.');
    await new Promise((res) => setTimeout(res, 1000));
    expect(u.app()).toBeNull();
  }, 10000);

  it('leaves another program on the port alone when the app is not running', async () => {
    const u = await user();
    const other = procs.spawn(process.execPath, ['-e', `require('http').createServer((q, s) => s.end('{}')).listen(${u.defaultPort}, '127.0.0.1')`], process.env);
    expect(await until(async () => (await probe(u.defaultPort)).state === 'foreign', 10000)).toBe(true);
    const r = await u.run(['stop']);
    expect(r).toMatchObject({ code: 0, out: `Not running. Port ${u.defaultPort} is used by another program.` });
    expect(alive(other.pid!)).toBe(true);
  }, 30000);

  it('refuses autostart', async () => {
    const u = await user();
    for (const argv of [['autostart', 'on'], ['autostart', 'off'], ['autostart'], ['autostart', '--port', '7810', 'on']]) {
      const r = await u.run(argv);
      expect(r.code).toBe(1);
      expect(r.err).toContain('managed by the installer');
    }
  });

  it('cannot stop another user’s app', async () => {
    const u = await user();
    const port = await freePort();
    expect((await u.run(['start', '--port', String(port)])).code).toBe(0);
    const app = u.app()!;
    const someoneElse = await user();
    expect((await someoneElse.run(['stop'])).code).toBe(0);
    expect(alive(app)).toBe(true);
    expect((await probe(port)).state).not.toBe('stopped');
  }, 30000);
});

describe('run in the desktop copy', () => {
  it('serves without the npm update check', async () => {
    const u = await user();
    expect((await u.run(['run', '--port', '7801'])).code).toBe(0);
    expect(runServer).toHaveBeenCalledTimes(1);
    expect(runServer.mock.calls[0]).toEqual([7801]);
  });
});

describe('updates in the desktop copy', () => {
  const newer = (dir: string) =>
    writeFileSync(join(dir, 'update.json'), JSON.stringify({ attemptedAt: new Date().toISOString(), checkedAt: new Date().toISOString(), latest: '9.9.9' }));
  const line = 'Update:    9.9.9 is available. Choose "Update to v9.9.9" from the tray menu';

  it('does not know _update-check', async () => {
    const u = await user();
    const r = await u.run(['_update-check']);
    expect(r.code).toBe(1);
    expect(r.err).toContain('Unknown command _update-check');
    expect(existsSync(join(u.dir, 'update.json'))).toBe(false);
  });

  it('prints the update line only while the app runs, and never an npm command', async () => {
    const u = await user();
    newer(u.dir);
    expect((await u.run(['status'])).out).not.toContain('Update:');
    expect((await u.run(['start', '--port', String(await freePort())])).code).toBe(0);
    const out = (await u.run(['status'])).out;
    const lines = out.split('\n');
    const core = lines.findIndex((l) => l.startsWith('Core:'));
    expect(lines[core + 1]).toBe(line);
    expect(lines[core + 2]).toMatch(/^At login:/);
    expect(out).not.toContain('npm');
  }, 40000);

  it('leaves status --json byte for byte as it was, running or not', async () => {
    const u = await user();
    const compare = async (running: boolean) => {
      rmSync(join(u.dir, 'update.json'), { force: true });
      const without = (await u.run(['status', '--json'])).out;
      newer(u.dir);
      const withUpdate = (await u.run(['status', '--json'])).out;
      expect(withUpdate).toBe(without);
      expect(without).toContain(`"desktop":{"running":${running}}`);
      expect(without).not.toContain('9.9.9');
    };
    await compare(false);
    expect((await u.run(['start', '--port', String(await freePort())])).code).toBe(0);
    await compare(true);
  }, 40000);
});
