import { get } from 'node:http';
import { DEFAULT_HOST, dataDir } from './config.ts';

export type Probe = { state: 'running'; version: string; api: number; pid: number; execPath?: string } | { state: 'stopped' } | { state: 'foreign' };

export const PROBE_MS = 2000;

function isCore(body: unknown): body is { version: string; api: number; pid: number; execPath?: unknown } {
  if (typeof body !== 'object' || body === null) return false;
  const b = body as Record<string, unknown>;
  return (
    b.name === 'alweice-hub' &&
    typeof b.version === 'string' &&
    Number.isInteger(b.api) &&
    Number.isInteger(b.pid) &&
    b.dataDir === dataDir()
  );
}

/** What is listening on 127.0.0.1:port: this core (same data folder), nothing, or something else */
export function probe(port: number, timeoutMs: number = PROBE_MS): Promise<Probe> {
  return new Promise((resolve) => {
    const req = get({ host: DEFAULT_HOST, port, path: '/api/hub', agent: false }, (res) => {
      let text = '';
      res.setEncoding('utf8');
      res.on('data', (chunk: string) => (text += chunk));
      res.on('end', () => {
        let body: unknown;
        try {
          body = JSON.parse(text);
        } catch {
          body = null;
        }
        resolve(res.statusCode === 200 && isCore(body)
            ? { state: 'running', version: body.version, api: body.api, pid: body.pid, ...(typeof body.execPath === 'string' ? { execPath: body.execPath } : {}) }
            : { state: 'foreign' });
      });
      res.on('error', () => resolve({ state: 'foreign' }));
    });
    const timer = setTimeout(() => req.destroy(new Error('timeout')), timeoutMs);
    req.on('close', () => clearTimeout(timer));
    req.on('error', (e: NodeJS.ErrnoException) => resolve(e.code === 'ECONNREFUSED' ? { state: 'stopped' } : { state: 'foreign' }));
  });
}
