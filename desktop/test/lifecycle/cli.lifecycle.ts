import { spawnSync } from 'node:child_process';
import { createServer, type Server } from 'node:http';
import { join } from 'node:path';
import { afterEach, describe, expect, inject, it, vi } from 'vitest';
import { desktopMain } from '../../../core/src/desktop-commands.ts';
import { alive, Apps, DESKTOP, hub, kill, PORT, portFree, REPO, until, type User } from './helpers.ts';

// The desktop app's alweice-hub, called directly with the unpackaged app as the program it starts

const apps = new Apps();
let occupier: Server | null = null;

afterEach(async () => {
  if (occupier) await new Promise((r) => occupier!.close(r));
  occupier = null;
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  await apps.cleanup();
  await until(() => portFree(PORT), 10000);
});

/** Where status and stop look when desktop.json has no port: the test port, never the user's 7800 */
async function cli(u: User, argv: string[], extraEnv: NodeJS.ProcessEnv = {}) {
  // The commands read desktop.json and the login item through this process's environment
  vi.stubEnv('HUB_DATA_DIR', u.dir);
  vi.stubEnv('HUB_SERVICE_NAME', u.env.HUB_SERVICE_NAME!);
  const out = vi.spyOn(console, 'log').mockImplementation(() => {});
  const err = vi.spyOn(console, 'error').mockImplementation(() => {});
  try {
    const code = await desktopMain(argv, { execPath: inject('electron'), execArgs: [DESKTOP], platform: process.platform, env: { ...u.env, ...extraEnv } }, { defaultPort: PORT });
    apps.track(u.desktopFile()?.pid);
    apps.track(u.corePid());
    return { code, out: out.mock.calls.flat().join('\n'), err: err.mock.calls.flat().join('\n') };
  } finally {
    out.mockRestore();
    err.mockRestore();
  }
}

async function statusJson(u: User) {
  const r = await cli(u, ['status', '--json']);
  expect(r.code).toBe(0);
  return JSON.parse(r.out) as { state: string; port: number; desktop: { running: boolean } };
}

describe("the desktop app's alweice-hub", () => {
  it('start runs the app in the background, a second start keeps one app, stop ends app and core', async () => {
    const u = apps.user();
    const first = await cli(u, ['start', '--port', String(PORT)]);
    expect(first.code, first.err).toBe(0);
    const app = u.desktopFile()!.pid!;
    const core = u.corePid()!;
    expect(await statusJson(u)).toMatchObject({ state: 'running', port: PORT, desktop: { running: true } });

    expect((await cli(u, ['start', '--port', String(PORT)])).code).toBe(0);
    // start returns once the core answers, before the copy it started has found the lock and left
    await new Promise((r) => setTimeout(r, 4000));
    expect(u.desktopFile()!.pid).toBe(app);

    const started = Date.now();
    const stop = await cli(u, ['stop']);
    expect(stop.code, stop.err).toBe(0);
    expect(Date.now() - started).toBeLessThan(8000);
    expect(alive(app)).toBe(false);
    expect(await until(() => !alive(core), 5000)).toBe(true);
    const after = await statusJson(u);
    expect(after, JSON.stringify(after)).toMatchObject({ state: 'stopped', desktop: { running: false } });
  });

  it('finds a core that moved off a taken default port, without --port', async () => {
    occupier = createServer((_req, res) => res.end(JSON.stringify({ name: 'something-else' })));
    await new Promise<void>((r) => occupier!.listen(PORT, '127.0.0.1', r));
    const u = apps.user({ ALWEICE_HUB_TEST_DEFAULT_PORT: String(PORT) });

    const start = await cli(u, ['start']);
    expect(start.code, start.err).toBe(0);
    const recorded = u.desktopFile()!;
    expect(recorded.port).not.toBe(PORT);
    const status = await cli(u, ['status', '--json']);
    console.log(`desktop.json: ${JSON.stringify(recorded)}`);
    console.log(`status --json: ${status.out}`);
    expect(JSON.parse(status.out)).toMatchObject({ state: 'running', port: recorded.port, desktop: { running: true } });

    const stop = await cli(u, ['stop']);
    expect(stop.code, stop.err).toBe(0);
    expect(alive(recorded.pid)).toBe(false);
    expect(await hub(recorded.port!)).toBeNull();
  });

  it('start fails at once without a desktop and starts nothing', async () => {
    const u = apps.user();
    // Linux has no SSH rule: no display is what tells it apart
    const r = await cli(u, ['start', '--port', String(PORT)], { SSH_CONNECTION: '1', DISPLAY: '', WAYLAND_DISPLAY: '' });
    expect(r.code).toBe(1);
    expect(r.err).toContain('Log in to the desktop first');
    await new Promise((res) => setTimeout(res, 2000));
    expect(u.desktopFile()).toBeNull();
    expect(await hub(PORT)).toBeNull();
  });

  it('a killed app takes its core with it', async () => {
    const u = apps.user();
    expect((await cli(u, ['start', '--port', String(PORT)])).code).toBe(0);
    const app = u.desktopFile()!.pid!;
    const core = u.corePid()!;
    kill(app);
    expect(await until(() => !alive(core), 5000)).toBe(true);
  });

  it('is what the launcher runs: Electron as Node running cli.js', () => {
    const u = apps.user();
    const r = spawnSync(inject('electron'), [join(REPO, 'core', 'dist', 'cli.js'), 'status', '--json'], {
      env: { ...u.env, ELECTRON_RUN_AS_NODE: '1' },
      encoding: 'utf8',
      windowsHide: true,
    });
    expect(r.status, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout).desktop).toEqual({ running: false });
  });
});
