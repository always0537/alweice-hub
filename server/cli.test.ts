import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { parseArgs, probe } from './cli.ts';

describe('parseArgs', () => {
  it('reads the command and options', () => {
    expect(parseArgs([])).toEqual({ command: 'help', port: 7800, json: false });
    expect(parseArgs(['status', '--json', '--port', '7801'])).toEqual({ command: 'status', port: 7801, json: true });
  });

  it('rejects bad input', () => {
    expect(() => parseArgs(['start', '--port', 'x'])).toThrow('--port');
    expect(() => parseArgs(['start', '--port', '70000'])).toThrow('--port');
    expect(() => parseArgs(['start', '--force'])).toThrow('Unknown option --force');
    expect(() => parseArgs(['start', 'now'])).toThrow('Unexpected argument now');
  });
});

describe('probe', () => {
  let server: Server | undefined;
  afterEach(() => server?.close());

  async function serve(handler: Parameters<typeof createServer>[1]) {
    server = createServer(handler);
    await new Promise<void>((r) => server!.listen(0, '127.0.0.1', r));
    return (server.address() as AddressInfo).port;
  }

  it('recognizes a running Hub', async () => {
    const port = await serve((_req, res) => res.end(JSON.stringify({ version: '1.2.3', pid: 42 })));
    expect(await probe(port)).toEqual({ state: 'running', version: '1.2.3', pid: 42 });
  });

  it('tells another program on the port apart', async () => {
    const port = await serve((_req, res) => res.end('<html>'));
    expect(await probe(port)).toEqual({ state: 'foreign' });
  });

  it('reports a free port as stopped', async () => {
    const port = await serve(() => {});
    server!.close();
    server = undefined;
    await new Promise((r) => setTimeout(r, 50));
    expect(await probe(port)).toEqual({ state: 'stopped' });
  });
});
