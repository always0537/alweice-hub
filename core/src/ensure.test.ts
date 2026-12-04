import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest';
import { main } from './commands.ts';
import { ensure } from './ensure.ts';
import { selfLaunch } from './launch.ts';
import { probe } from './probe.ts';
import { serviceManager } from './service/index.ts';
import { getStatus } from './status.ts';
import { stopCore } from './stop.ts';

// Registers a real login item under HUB_SERVICE_NAME (alweice-hub-test, from vitest.setup.ts) and starts real cores from dist/

// Outside the OS ephemeral ranges, so other test files' port-0 listeners can't be handed a port a core here takes
async function freePort(): Promise<number> {
  for (;;) {
    const port = 17000 + Math.floor(Math.random() * 3000);
    const s = createServer();
    const free = await new Promise<boolean>((r) => {
      s.once('error', () => r(false));
      s.listen(port, '127.0.0.1', () => r(true));
    });
    if (free) {
      await new Promise((r) => s.close(r));
      return port;
    }
  }
}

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

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

afterAll(async () => {
  for (const port of ports) await stopCore(port);
  if (await manager.available()) await manager.uninstall();
}, 60000);

describe('the core lifecycle', () => {
  it('installs, reinstalls, stops and uninstalls', async () => {
    const port = await freePort();
    ports.push(port);
    const p = String(port);
    const io = capture();
    const available = await manager.available();

    expect(await main(['install', '--port', p]), io.take()).toBe(0);
    const first = await getStatus(port);
    expect(first.state).toBe('running');
    if (available) {
      expect(first.autostart).toBe(true);
      expect(first.launcher).toEqual(selfLaunch().argv);
    } else expect(first.autostart).toBeNull();
    io.take();

    expect(await main(['install', '--port', p]), io.take()).toBe(0);
    const second = await getStatus(port);
    expect({ ...second, pid: undefined }).toEqual({ ...first, pid: undefined });
    expect(second.pid).toBe(first.pid);
    io.take();

    expect(await main(['stop', '--port', p])).toBe(0);
    expect(io.take()).toBe('Stopped.');
    expect(await probe(port)).toEqual({ state: 'stopped' });
    expect(await main(['stop', '--port', p])).toBe(0);
    expect(io.take()).toBe('Not running.');

    expect(await main(['uninstall', '--port', p])).toBe(0);
    expect(io.take()).toMatch(available ? /^No longer starts at login/ : /^Not registered\.$/);
    expect((await getStatus(port)).autostart).toBe(available ? false : null);
    expect(await main(['uninstall', '--port', p])).toBe(0);
    expect(io.take()).toBe('Not registered.');
  }, 90000);

  it('moves the login item to a new port and stops its core on uninstall', async () => {
    const [a, b] = [await freePort(), await freePort()];
    ports.push(a, b);
    const io = capture();
    expect(await main(['install', '--port', String(a)]), io.take()).toBe(0);
    expect(await main(['install', '--port', String(b)]), io.take()).toBe(0);
    expect((await probe(b)).state).toBe('running');
    if (await manager.available()) {
      expect(await probe(a)).toEqual({ state: 'stopped' });
      expect(await manager.registeredPort()).toBe(b);
    }
    expect(await main(['uninstall', '--port', String(a)]), io.take()).toBe(0);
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
    const r = await ensure({ port, mode: 'start' });
    expect(r, r.message).toMatchObject({ ok: true, action: 'start-registered' });
    expect((await probe(port)).state).toBe('running');
    vi.unstubAllEnvs();
    expect(await stopCore(port)).toEqual({ ok: true, message: 'Stopped.' });
    await manager.uninstall();
  }, 90000);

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
      // A service manager would restart a core that exits non-zero, which can't free the port
      expect(await main(['run', '--port', String(port)])).toBe(0);
      expect(io.take()).toBe(`Port ${port} is used by another program.`);
    } finally {
      if (server) await new Promise((r) => server!.close(r));
    }
  }, 30000);
});
