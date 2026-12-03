import type { Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { startHub } from './hub.ts';

let server: Server;
let base: string;
beforeAll(async () => {
  server = await startHub({ port: 0 });
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});
afterAll(() => server.close());

describe('POST /api/hub/stop', () => {
  it('refuses a request without the CLI header, as a web page would send it', async () => {
    const r = await fetch(`${base}/api/hub/stop`, { method: 'POST', headers: { 'Content-Type': 'text/plain' }, body: 'x' });
    expect(r.status).toBe(403);
  });

  it('does not approve the preflight a page needs to send the header', async () => {
    const r = await fetch(`${base}/api/hub/stop`, {
      method: 'OPTIONS',
      headers: { Origin: 'https://example.com', 'Access-Control-Request-Method': 'POST', 'Access-Control-Request-Headers': 'x-alweice-hub-stop' },
    });
    expect(r.headers.get('access-control-allow-origin')).toBeNull();
    expect(r.headers.get('access-control-allow-headers')).toBeNull();
  });
});
