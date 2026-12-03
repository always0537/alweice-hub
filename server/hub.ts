// One process serves the web app (dist/) and /api
import { createServer, type Server } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { crossSite, handleApi, isLoopback } from './api.ts';
import { DEFAULT_HOST, DEFAULT_PORT, STOP_HEADER } from './config.ts';
import { shutdownSessions } from './sessions.ts';

const DIST = fileURLToPath(new URL('../dist/', import.meta.url));

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.json': 'application/json; charset=utf-8',
};

async function serveStatic(pathname: string): Promise<{ body: Buffer; type: string } | null> {
  const file = normalize(join(DIST, decodeURIComponent(pathname)));
  // Reject paths that escape dist/ with ../
  if (!file.startsWith(DIST.endsWith(sep) ? DIST : DIST + sep)) return null;
  try {
    if (!(await stat(file)).isFile()) return null;
    return { body: await readFile(file), type: TYPES[extname(file)] ?? 'application/octet-stream' };
  } catch {
    return null;
  }
}

export type HubOptions = { host?: string; port?: number };

/** Resolves once listening; rejects with the listen error (e.g. EADDRINUSE). */
export function startHub({ host = DEFAULT_HOST, port = DEFAULT_PORT }: HubOptions = {}): Promise<Server> {
  let stopping = false;
  async function stop() {
    if (stopping) return;
    stopping = true;
    await shutdownSessions();
    server.close();
    server.closeAllConnections();
    process.exit(0);
  }

  const server = createServer(async (req, res) => {
    // Lets the alweice-hub CLI stop a Hub that no service manager owns (Windows).
    // A web page can't send STOP_HEADER without a CORS preflight, which the Hub never approves.
    if (req.method === 'POST' && req.url === '/api/hub/stop') {
      res.statusCode = isLoopback(req) && !crossSite(req) && req.headers[STOP_HEADER] === '1' ? 202 : 403;
      res.end();
      if (res.statusCode === 202) void stop();
      return;
    }
    if (await handleApi(req, res)) return;
    const pathname = new URL(req.url ?? '/', 'http://localhost').pathname;
    const hit = (await serveStatic(pathname)) ?? (await serveStatic('/index.html'));
    if (!hit) {
      res.statusCode = 404;
      return res.end('dist/ not found. Run npm run build first.');
    }
    res.setHeader('Content-Type', hit.type);
    res.end(hit.body);
  });

  for (const signal of ['SIGINT', 'SIGTERM'] as const) process.once(signal, () => void stop());

  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, host, () => {
      server.off('error', reject);
      resolve(server);
    });
  });
}
