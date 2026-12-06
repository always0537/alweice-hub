import { request } from 'node:http';
import { connect, createServer as createNetServer, type AddressInfo } from 'node:net';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { dataDir } from './config.ts';
import { startServer, type RunningServer } from './server.ts';
import { API, VERSION } from './version.ts';

async function freePort(): Promise<number> {
  const s = createNetServer();
  await new Promise<void>((r) => s.listen(0, '127.0.0.1', r));
  const { port } = s.address() as AddressInfo;
  await new Promise((r) => s.close(r));
  return port;
}

type Reply = { status: number; body: string };

function send(port: number, method: string, path: string, headers: Record<string, string> = {}): Promise<Reply> {
  return new Promise((resolve, reject) => {
    const req = request({ host: '127.0.0.1', port, method, path, headers, agent: false }, (res) => {
      let body = '';
      res.on('data', (c) => (body += c));
      res.on('end', () => resolve({ status: res.statusCode ?? 0, body }));
    });
    req.on('error', reject);
    req.end();
  });
}

describe('startServer', () => {
  let server: RunningServer | undefined;
  let port = 0;
  const onStop = vi.fn();

  afterEach(async () => {
    await server?.close();
    server = undefined;
    onStop.mockReset();
  });

  async function start() {
    port = await freePort();
    server = await startServer({ port, onStop });
  }

  it('reports itself on GET /api/hub', async () => {
    await start();
    const r = await send(port, 'GET', '/api/hub');
    expect(r.status).toBe(200);
    expect(JSON.parse(r.body)).toEqual({ name: 'alweice-hub', version: VERSION, api: API, pid: process.pid, dataDir: dataDir(), execPath: process.execPath });
  });

  it('refuses an unknown domain in Host', async () => {
    await start();
    const r = await send(port, 'GET', '/api/hub', { Host: 'evil.example' });
    expect(r).toEqual({ status: 403, body: '{"error":"forbidden"}' });
  });

  it('accepts localhost as Host', async () => {
    await start();
    expect((await send(port, 'GET', '/api/hub', { Host: `localhost:${port}` })).status).toBe(200);
  });

  it('stops only with the stop header and no foreign Origin', async () => {
    await start();
    expect(await send(port, 'POST', '/api/hub/stop')).toEqual({ status: 403, body: '{"error":"forbidden"}' });
    const foreign = await send(port, 'POST', '/api/hub/stop', { 'x-alweice-hub-stop': '1', Origin: 'http://evil.example' });
    expect(foreign).toEqual({ status: 403, body: '{"error":"forbidden"}' });
    expect(onStop).not.toHaveBeenCalled();
    expect(await send(port, 'POST', '/api/hub/stop', { 'x-alweice-hub-stop': '1' })).toEqual({ status: 202, body: '' });
    await vi.waitFor(() => expect(onStop).toHaveBeenCalledTimes(1));
  });

  it('answers 404 for other methods and paths', async () => {
    await start();
    expect(await send(port, 'GET', '/api/hub/stop')).toEqual({ status: 404, body: '{"error":"not found"}' });
    expect((await send(port, 'POST', '/api/hub')).status).toBe(404);
    expect((await send(port, 'GET', '/')).status).toBe(404);
  });

  it('survives a request target that URL cannot parse', async () => {
    await start();
    const raw = await new Promise<string>((resolve, reject) => {
      const socket = connect(port, '127.0.0.1', () => socket.end('GET http://%zz/ HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n'));
      let text = '';
      socket.on('data', (c) => (text += c));
      socket.on('end', () => resolve(text));
      socket.on('error', reject);
    });
    expect(raw).toMatch(/^HTTP\/1\.1 (400|404) /);
    expect((await send(port, 'GET', '/api/hub')).status).toBe(200);
  });

  it('rejects when the port is taken', async () => {
    await start();
    await expect(startServer({ port, onStop })).rejects.toMatchObject({ code: 'EADDRINUSE' });
  });
});

describe('the core has no update endpoints', () => {
  let server: RunningServer | undefined;

  afterEach(async () => {
    await server?.close();
    server = undefined;
  });

  it('answers 404 to GET and POST on every update path', async () => {
    // Above 7800, the user's own core, and away from the 7801 the lifecycle tests use
    let port = 7849;
    while (!server) {
      port++;
      try {
        server = await startServer({ port, onStop: () => {} });
      } catch (e) {
        if ((e as NodeJS.ErrnoException).code !== 'EADDRINUSE' || port >= 7899) throw e;
      }
    }
    for (const path of ['/api/update', '/api/hub/update', '/api/update/check']) {
      for (const method of ['GET', 'POST']) expect((await send(port, method, path)).status, `${method} ${path}`).toBe(404);
    }
  });
});
