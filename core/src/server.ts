import { createServer, type ServerResponse } from 'node:http';
import { DEFAULT_HOST, STOP_HEADER, dataDir } from './config.ts';
import { crossSite, isLoopback } from './guard.ts';
import { API, VERSION } from './version.ts';

export type ServerOptions = { port: number; onStop: () => void };
export type RunningServer = { close(): Promise<void> };

function json(res: ServerResponse, status: number, body: unknown) {
  res.statusCode = status;
  res.setHeader('Content-Type', 'application/json');
  res.end(JSON.stringify(body));
}

/** Resolves once listening; rejects with the listen error (e.g. EADDRINUSE). */
export function startServer({ port, onStop }: ServerOptions): Promise<RunningServer> {
  let stopping = false;
  const server = createServer((req, res) => {
    if (crossSite(req)) return json(res, 403, { error: 'forbidden' });
    let path: string;
    try {
      path = new URL(req.url ?? '/', 'http://localhost').pathname;
    } catch {
      // Node's HTTP parser accepts targets such as `http://%zz/` that URL rejects; a throw here would end the core
      return json(res, 404, { error: 'not found' });
    }
    if (req.method === 'GET' && path === '/api/hub') {
      return json(res, 200, { name: 'alweice-hub', version: VERSION, api: API, pid: process.pid, dataDir: dataDir(), execPath: process.execPath });
    }
    if (req.method === 'POST' && path === '/api/hub/stop') {
      // A web page can't send STOP_HEADER without a CORS preflight, which the core never approves
      if (!isLoopback(req) || req.headers[STOP_HEADER] !== '1') return json(res, 403, { error: 'forbidden' });
      res.statusCode = 202;
      if (stopping) return res.end();
      stopping = true;
      res.end(onStop);
      return;
    }
    json(res, 404, { error: 'not found' });
  });

  const close = () =>
    new Promise<void>((resolve) => {
      server.close(() => resolve());
      server.closeAllConnections();
    });

  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, DEFAULT_HOST, () => {
      server.off('error', reject);
      resolve({ close });
    });
  });
}
