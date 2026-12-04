import { createServer, type RequestListener, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { dataDir } from './config.ts';
import { probe } from './probe.ts';
import { startServer } from './server.ts';
import { API, VERSION } from './version.ts';

describe('probe', () => {
  let server: Server | undefined;
  afterEach(async () => {
    if (server) await new Promise((r) => server!.close(r));
    server = undefined;
  });

  async function serve(handler: RequestListener): Promise<number> {
    server = createServer(handler);
    await new Promise<void>((r) => server!.listen(0, '127.0.0.1', r));
    return (server.address() as AddressInfo).port;
  }

  async function freePort(): Promise<number> {
    const port = await serve(() => {});
    await new Promise((r) => server!.close(r));
    server = undefined;
    return port;
  }

  it('reports a free port as stopped', async () => {
    expect(await probe(await freePort())).toEqual({ state: 'stopped' });
  });

  it('recognizes a running core', async () => {
    const port = await freePort();
    const core = await startServer({ port, onStop: () => {} });
    try {
      expect(await probe(port)).toEqual({ state: 'running', version: VERSION, api: API, pid: process.pid, execPath: process.execPath });
    } finally {
      await core.close();
    }
  });

  it('calls another program foreign', async () => {
    const port = await serve((_req, res) => res.end(JSON.stringify({ name: 'something-else', version: '1.0.0' })));
    expect(await probe(port)).toEqual({ state: 'foreign' });
  });

  it('calls a core with another data folder foreign', async () => {
    const body = { name: 'alweice-hub', version: VERSION, api: API, pid: 42, dataDir: `${dataDir()}-other` };
    const port = await serve((_req, res) => res.end(JSON.stringify(body)));
    expect(await probe(port)).toEqual({ state: 'foreign' });
  });

  it('calls a non-200 answer foreign', async () => {
    const port = await serve((_req, res) => {
      res.statusCode = 500;
      res.end('{}');
    });
    expect(await probe(port)).toEqual({ state: 'foreign' });
  });
});
