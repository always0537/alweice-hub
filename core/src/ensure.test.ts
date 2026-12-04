import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest';
import { freePort } from '../test/helpers.ts';
import { main } from './commands.ts';
import { ensure } from './ensure.ts';
import { selfLaunch } from './launch.ts';
import { probe } from './probe.ts';
import { serviceManager } from './service/index.ts';
import { label } from './service/launchd.ts';
import { run } from './service/types.ts';
import { getStatus } from './status.ts';
import { stopCore } from './stop.ts';

// Registers a real login item under HUB_SERVICE_NAME (alweice-hub-test, from vitest.setup.ts) and starts real cores from dist/

function capture() {
  const out = vi.spyOn(console, 'log').mockImplementation(() => {});
  const err = vi.spyOn(console, 'error').mockImplementation(() => {});
  const text = () => [...out.mock.calls, ...err.mock.calls].flat().join('\n');
  return {
    take() {
      const t = text();
      out.mockClear();
      err.mockClear();
      return t;
    },
  };
}

const manager = serviceManager();
const ports: number[] = [];
// The desktop app's copy keeps PRD-01's install and uninstall until the app manages the core itself
const desktop = { platform: process.platform, execPath: process.execPath, electron: true };

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

afterAll(async () => {
  for (const port of ports) await stopCore(port);
  if (await manager.available()) await manager.uninstall();
}, 60000);

describe('the npm copy', () => {
  it('turns the login item on and off without starting or stopping the core', async () => {
    const port = await freePort();
    ports.push(port);
    const p = String(port);
    const io = capture();
    const available = await manager.available();

    expect(await main(['autostart', 'on', '--port', p]), io.take()).toBe(available ? 0 : 1);
    let s = await getStatus(port);
    expect(s.autostart).toBe(available ? true : null);
    if (available) expect(await manager.registeredPort()).toBe(port);
    expect(s.state).toBe('stopped');

    expect(await main(['start', '--port', p]), io.take()).toBe(0);
    s = await getStatus(port);
    expect(s.state).toBe('running');
    if (process.platform === 'darwin') {
      // Never handed to launchd: start runs the core itself
      expect((await run('launchctl', ['print', `gui/${process.getuid!()}/${label()}`], { timeoutMs: 10000 })).code).not.toBe(0);
    }
    const pid = s.pid;

    expect(await main(['autostart', 'off']), io.take()).toBe(0);
    s = await getStatus(port);
    expect(s.autostart).toBe(available ? false : null);
    expect(s.state).toBe('running');
    expect(s.pid).toBe(pid);

    expect(await main(['stop', '--port', p])).toBe(0);
    expect(io.take()).toBe('Stopped.');
    expect(await probe(port)).toEqual({ state: 'stopped' });
    expect(await main(['autostart', 'off'])).toBe(0);
    expect(io.take()).toBe('Not registered.');
  }, 30000);

  it('refuses to start when another program has the port', async () => {
    let server: Server | undefined;
    try {
      server = createServer((_req, res) => res.end('<html>'));
      await new Promise<void>((r) => server!.listen(0, '127.0.0.1', r));
      const port = (server.address() as AddressInfo).port;
      const io = capture();
      expect(await main(['start', '--port', String(port)])).toBe(1);
      expect(io.take()).toContain(`Port ${port} is used by another program`);
      expect(await main(['stop', '--port', String(port)])).toBe(0);
      expect(io.take()).toBe(`Not running. Port ${port} is used by another program.`);
      expect(await main(['run', '--port', String(port)])).toBe(1);
      expect(io.take()).toBe(`Port ${port} is used by another program.`);
    } finally {
      if (server) await new Promise((r) => server!.close(r));
    }
  }, 30000);
});

describe('the core lifecycle in the desktop copy', () => {
  it('installs, reinstalls, stops and uninstalls', async () => {
    const port = await freePort();
    ports.push(port);
    const p = String(port);
    const io = capture();
    const available = await manager.available();

    expect(await main(['install', '--port', p], desktop), io.take()).toBe(0);
    const first = await getStatus(port);
    expect(first.state).toBe('running');
    if (available) {
      expect(first.autostart).toBe(true);
      expect(first.launcher).toEqual(selfLaunch().argv);
    } else expect(first.autostart).toBeNull();
    io.take();

    expect(await main(['install', '--port', p], desktop), io.take()).toBe(0);
    const second = await getStatus(port);
    expect({ ...second, pid: undefined }).toEqual({ ...first, pid: undefined });
    expect(second.pid).toBe(first.pid);
    io.take();

    expect(await main(['install', '--if-none', '--port', p], desktop), io.take()).toBe(0);
    expect((await getStatus(port)).pid).toBe(first.pid);
    io.take();

    expect(await main(['stop', '--port', p], desktop)).toBe(0);
    expect(io.take()).toBe('Stopped.');
    expect(await probe(port)).toEqual({ state: 'stopped' });
    expect(await main(['stop', '--port', p], desktop)).toBe(0);
    expect(io.take()).toBe('Not running.');

    expect(await main(['uninstall', '--port', p], desktop)).toBe(0);
    expect(io.take()).toMatch(available ? /^No longer starts at login/ : /^Not registered\.$/);
    expect((await getStatus(port)).autostart).toBe(available ? false : null);
    expect(await main(['uninstall', '--port', p], desktop)).toBe(0);
    expect(io.take()).toBe('Not registered.');
  }, 90000);

  it('moves the login item to a new port and stops its core on uninstall', async () => {
    const [a, b] = [await freePort(), await freePort()];
    ports.push(a, b);
    const io = capture();
    expect(await main(['install', '--port', String(a)], desktop), io.take()).toBe(0);
    expect(await main(['install', '--port', String(b)], desktop), io.take()).toBe(0);
    expect((await probe(b)).state).toBe('running');
    if (await manager.available()) {
      expect(await probe(a)).toEqual({ state: 'stopped' });
      expect(await manager.registeredPort()).toBe(b);
    }
    expect(await main(['uninstall', '--port', String(a)], desktop), io.take()).toBe(0);
    expect(await probe(b)).toEqual({ state: 'stopped' });
    await stopCore(a);
  }, 120000);

  it('starts the login item when it points at another copy', async () => {
    if (!(await manager.available())) return;
    const port = await freePort();
    ports.push(port);
    await manager.install(selfLaunch(), port);
    // Makes this process see the login item as someone else's; the core it starts doesn't inherit the variable
    vi.stubEnv('ALWEICE_HUB_LAUNCHER', process.platform === 'win32' ? 'C:\\nowhere\\Alweice Hub.cmd' : '/nowhere/alweice-hub');
    const r = await ensure({ port, mode: 'install-if-none' });
    expect(r, r.message).toMatchObject({ ok: true, action: 'start-registered' });
    expect((await probe(port)).state).toBe('running');
    vi.unstubAllEnvs();
    expect(await stopCore(port)).toEqual({ ok: true, foreign: false, message: 'Stopped.' });
    await manager.uninstall();
  }, 90000);
});
