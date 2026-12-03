import type { IncomingMessage, ServerResponse } from 'node:http';
import { Readable } from 'node:stream';
import { describe, expect, it } from 'vitest';
import { handleApi } from './api.ts';

function request(method: string, url: string, remoteAddress: string) {
  const req = Object.assign(Readable.from([]), { method, url, socket: { remoteAddress }, headers: {} }) as unknown as IncomingMessage;
  const res = {
    statusCode: 0,
    body: '',
    setHeader() {},
    end(chunk?: string) {
      this.body = chunk ?? '';
    },
  };
  return { res, run: () => handleApi(req, res as unknown as ServerResponse) };
}

describe('LAN access', () => {
  it('refuses changes from another machine', async () => {
    for (const method of ['POST', 'PATCH', 'DELETE']) {
      const r = request(method, '/api/sessions', '192.168.1.20');
      await r.run();
      expect(r.res.statusCode).toBe(403);
      expect(JSON.parse(r.res.body)).toEqual({ error: { key: 'error.lanReadOnly' } });
    }
  });

  it('lets another machine read', async () => {
    const r = request('GET', '/api/machines', '192.168.1.20');
    await r.run();
    expect(r.res.statusCode).toBe(200);
  });

  it('lets this machine make changes', async () => {
    for (const address of ['127.0.0.1', '::1', '::ffff:127.0.0.1']) {
      const r = request('POST', '/api/no-such-route', address);
      await r.run();
      expect(r.res.statusCode).toBe(404);
    }
  });

  it('leaves non-API paths to the caller', async () => {
    expect(await request('GET', '/index.html', '192.168.1.20').run()).toBe(false);
  });
});
