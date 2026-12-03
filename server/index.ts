// Production entry: one process serves the web app (dist/) and /api. Binds to 127.0.0.1 only;
// reaching it from other devices is up to you (a tunnel or reverse proxy).
// Usage: npm run build && npm start
import { createServer } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { handleApi } from './api.ts';

const HOST = '127.0.0.1';
const PORT = 7800;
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

const server = createServer(async (req, res) => {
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

server.listen(PORT, HOST, () => console.log(`Alweice Agent Hub: http://${HOST}:${PORT}`));
