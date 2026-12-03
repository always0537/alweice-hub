import type { IncomingMessage, ServerResponse } from 'node:http';
import { hostname } from 'node:os';
import { Readable } from 'node:stream';
import { describe, expect, it } from 'vitest';
import { handleApi } from './api.ts';

function request(method: string, url: string, remoteAddress: string, headers: Record<string, string> = {}) {
  const req = Object.assign(Readable.from([]), { method, url, socket: { remoteAddress }, headers }) as unknown as IncomingMessage;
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

  it("doesn't let another machine make the Hub connect over SSH", async () => {
    const r = request('POST', '/api/machines/m-12345678/remote/check', '192.168.1.20');
    await r.run();
    expect(r.res.statusCode).toBe(403);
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

describe('requests from other sites', () => {
  const refusal = async (method: string, headers: Record<string, string>) => {
    const r = request(method, '/api/no-such-route', '127.0.0.1', headers);
    await r.run();
    return r.res.statusCode === 403 ? JSON.parse(r.res.body).error.key : r.res.statusCode;
  };

  it('refuses changes sent by another page', async () => {
    expect(await refusal('POST', { host: '127.0.0.1:7800', origin: 'https://example.com' })).toBe('error.foreignOrigin');
    expect(await refusal('POST', { host: '127.0.0.1:7800', origin: 'null' })).toBe('error.foreignOrigin');
    expect(await refusal('DELETE', { host: '127.0.0.1:7800', origin: 'http://localhost:7800' })).toBe('error.foreignOrigin');
  });

  it("accepts the Hub's own pages and programs that send no Origin", async () => {
    expect(await refusal('POST', { host: '127.0.0.1:7800', origin: 'http://127.0.0.1:7800' })).toBe(404);
    expect(await refusal('POST', { host: 'localhost:7801', origin: 'http://localhost:7801' })).toBe(404);
    expect(await refusal('POST', { host: '[::1]:7800', origin: 'http://[::1]:7800' })).toBe(404);
    expect(await refusal('POST', { host: '127.0.0.1:7800' })).toBe(404);
    expect(await refusal('GET', { host: '127.0.0.1:7800', origin: 'https://example.com' })).toBe(404);
  });

  it('refuses a domain name pointed at this machine, even for reads', async () => {
    expect(await refusal('GET', { host: 'evil.example:7800' })).toBe('error.badHost');
    expect(await refusal('POST', { host: 'evil.example:7800', origin: 'http://evil.example:7800' })).toBe('error.badHost');
    expect(await refusal('GET', { host: '192.168.1.20:7800' })).toBe(404);
  });

  it("accepts this machine's .local name and an HTTPS page on the same host", async () => {
    const local = `${hostname()}.local:7800`;
    expect(await refusal('POST', { host: local, origin: `http://${local}` })).toBe(404);
    expect(await refusal('POST', { host: '10.0.0.5', origin: 'https://10.0.0.5' })).toBe(404);
  });

  it('accepts the names in HUB_ALLOWED_HOSTS, also when a proxy rewrites Host', async () => {
    expect(await refusal('GET', { host: 'hub.example.com' })).toBe('error.badHost');
    process.env.HUB_ALLOWED_HOSTS = 'other.test, Hub.Example.com';
    try {
      expect(await refusal('POST', { host: 'hub.example.com', origin: 'https://hub.example.com' })).toBe(404);
      expect(await refusal('POST', { host: '127.0.0.1:7800', origin: 'https://hub.example.com' })).toBe(404);
      expect(await refusal('POST', { host: '127.0.0.1:7800', origin: 'https://evil.example' })).toBe('error.foreignOrigin');
    } finally {
      delete process.env.HUB_ALLOWED_HOSTS;
    }
  });
});
