import type { IncomingMessage, ServerResponse } from 'node:http';
import { isIP } from 'node:net';
import { hostname } from 'node:os';
import { adapters } from './agents/index.ts';
import { UserError } from './errors.ts';
import { VERSION } from './version.ts';
import { listFolder, readFileView, readImage } from './files.ts';
import { addMachine, getMachine, getRemote, listMachines, removeMachine } from './machines.ts';
import { installRemote, remoteStatus, startRemote } from './remote/deploy.ts';
import { addProfile, listProfiles, removeProfile, updateProfile } from './profiles.ts';
import {
  answer,
  cancel,
  createSession,
  getItems,
  listExistingSessions,
  prefetchExistingSessions,
  listSessions,
  removeSession,
  resume,
  sendMessage,
  subscribe,
  syncAgentName,
  updateSession,
} from './sessions.ts';
import type { AgentInfo, DirListing, Msg } from '../src/types.ts';

const MAX_BODY = 64 * 1024;

/** A response that is not JSON */
class Raw {
  data: Uint8Array;
  headers: Record<string, string>;
  constructor(data: Uint8Array, headers: Record<string, string>) {
    this.data = data;
    this.headers = headers;
  }
}

function send(res: ServerResponse, status: number, body?: unknown) {
  res.statusCode = status;
  if (body === undefined) return res.end();
  if (body instanceof Raw) {
    for (const [k, v] of Object.entries(body.headers)) res.setHeader(k, v);
    res.setHeader('Content-Length', body.data.length);
    return res.end(body.data);
  }
  res.setHeader('Content-Type', 'application/json; charset=utf-8');
  res.end(JSON.stringify(body));
}

const sendError = (res: ServerResponse, status: number, error: Msg) => send(res, status, { error });

async function readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
  let size = 0;
  const chunks: Buffer[] = [];
  for await (const chunk of req) {
    size += (chunk as Buffer).length;
    if (size > MAX_BODY) throw new UserError(413, 'error.bodyTooLarge');
    chunks.push(chunk as Buffer);
  }
  if (chunks.length === 0) return {};
  try {
    const data: unknown = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    if (typeof data !== 'object' || data === null || Array.isArray(data)) throw new Error();
    return data as Record<string, unknown>;
  } catch {
    throw new UserError(400, 'error.badJson');
  }
}

async function scanAgents(machineId: string): Promise<AgentInfo[]> {
  const { host } = getMachine(machineId);
  return Promise.all(
    adapters.map(async (a) => {
      const found = await a.detect(host);
      return {
        kind: a.kind,
        label: a.label,
        protocol: a.protocol,
        installed: !!found,
        path: found?.path,
        version: found?.version,
        supportsConfigDir: a.supportsConfigDir,
        defaultConfigDir: a.defaultConfigDir(host),
        configDirs: found ? await a.findConfigDirs(host) : [],
      };
    }),
  );
}

async function listDirs(machineId: string, rawPath: string | null): Promise<DirListing> {
  const { host } = getMachine(machineId);
  const path = host.resolvePath(rawPath || host.homeDir);
  if (!(await host.isDir(path))) throw new UserError(400, 'error.dirNotFound', { path });
  let dirs: string[];
  try {
    dirs = await host.listDirs(path);
  } catch {
    throw new UserError(403, 'error.dirForbidden', { path });
  }
  return { path, parent: host.parentOf(path), dirs, roots: await host.roots() };
}

type Route = [method: string, pattern: RegExp, handler: (m: string[], req: IncomingMessage, url: URL) => Promise<[number, unknown?]>];

const routes: Route[] = [
  ['GET', /^\/api\/hub$/, async () => [200, { version: VERSION, pid: process.pid, platform: process.platform, arch: process.arch }]],
  ['GET', /^\/api\/machines$/, async () => [200, listMachines()]],
  ['POST', /^\/api\/machines$/, async (_m, req) => [201, await addMachine(await readJson(req))]],
  ['DELETE', /^\/api\/machines\/([\w-]+)$/, async ([id]) => (removeMachine(id), [204])],
  ['POST', /^\/api\/machines\/([\w-]+)\/remote\/check$/, async ([id]) => [200, await remoteStatus(getRemote(id).ssh)]],
  ['POST', /^\/api\/machines\/([\w-]+)\/remote\/install$/, async ([id]) => [200, await installRemote(getRemote(id).ssh)]],
  ['POST', /^\/api\/machines\/([\w-]+)\/remote\/start$/, async ([id]) => [200, await startRemote(getRemote(id).ssh)]],
  [
    'GET',
    /^\/api\/profiles$/,
    async () => {
      void prefetchExistingSessions();
      return [200, await listProfiles()];
    },
  ],
  ['GET', /^\/api\/machines\/([\w-]+)\/agents$/, async ([id]) => [200, await scanAgents(id)]],
  ['GET', /^\/api\/machines\/([\w-]+)\/dirs$/, async ([id], _req, url) => [200, await listDirs(id, url.searchParams.get('path'))]],
  ['GET', /^\/api\/machines\/([\w-]+)\/profiles$/, async ([id]) => [200, await listProfiles(getMachine(id).id)]],
  ['POST', /^\/api\/machines\/([\w-]+)\/profiles$/, async ([id], req) => [201, await addProfile(id, await readJson(req))]],
  [
    'PATCH',
    /^\/api\/machines\/([\w-]+)\/profiles\/([\w-]+)$/,
    async ([id, pid], req) => {
      const profile = await updateProfile(id, pid, await readJson(req));
      syncAgentName(profile.id, profile.name);
      return [200, profile];
    },
  ],
  [
    'DELETE',
    /^\/api\/machines\/([\w-]+)\/profiles\/([\w-]+)$/,
    async ([id, pid]) => {
      await removeProfile(id, pid);
      return [204];
    },
  ],

  [
    'GET',
    /^\/api\/profiles\/([\w-]+)\/existing-sessions$/,
    async ([id], _req, url) => [200, await listExistingSessions({ profileId: id, cwd: url.searchParams.get('cwd') })],
  ],
  ['GET', /^\/api\/sessions$/, async () => [200, await listSessions()]],
  ['POST', /^\/api\/sessions$/, async (_m, req) => [201, await createSession(await readJson(req))]],
  ['GET', /^\/api\/sessions\/([\w-]+)\/items$/, async ([id]) => [200, await getItems(id)]],
  ['PATCH', /^\/api\/sessions\/([\w-]+)$/, async ([id], req) => [200, await updateSession(id, await readJson(req))]],
  ['DELETE', /^\/api\/sessions\/([\w-]+)$/, async ([id]) => (await removeSession(id), [204])],
  ['POST', /^\/api\/sessions\/([\w-]+)\/messages$/, async ([id], req) => (await sendMessage(id, (await readJson(req)).text), [204])],
  ['POST', /^\/api\/sessions\/([\w-]+)\/answer$/, async ([id], req) => (answer(id, await readJson(req)), [204])],
  ['POST', /^\/api\/sessions\/([\w-]+)\/cancel$/, async ([id]) => (await cancel(id), [204])],
  ['POST', /^\/api\/sessions\/([\w-]+)\/resume$/, async ([id]) => [200, await resume(id)]],
  ['GET', /^\/api\/machines\/([\w-]+)\/files$/, async ([id], _req, url) => [200, await listFolder(getMachine(id).host, url.searchParams.get('path'))]],
  ['GET', /^\/api\/machines\/([\w-]+)\/file$/, async ([id], _req, url) => [200, await readFileView(getMachine(id).host, url.searchParams.get('path'))]],
  [
    'GET',
    /^\/api\/machines\/([\w-]+)\/raw$/,
    async ([id], _req, url) => {
      const { data, mime } = await readImage(getMachine(id).host, url.searchParams.get('path'));
      // SVG can carry script: never let it run, even when the URL is opened directly
      const headers = {
        'Content-Type': mime,
        'Cache-Control': 'no-cache',
        'X-Content-Type-Options': 'nosniff',
        'Content-Security-Policy': "default-src 'none'; style-src 'unsafe-inline'; sandbox",
      };
      return [200, new Raw(data, headers)];
    },
  ],
];

function openEvents(req: IncomingMessage, res: ServerResponse) {
  res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8', 'Cache-Control': 'no-cache', Connection: 'keep-alive' });
  res.write('retry: 2000\n\n');
  const off = subscribe((e) => res.write(`data: ${JSON.stringify(e)}\n\n`));
  // Keeps proxies from closing an idle stream
  const ping = setInterval(() => res.write(': ping\n\n'), 25000);
  req.on('close', () => {
    off();
    clearInterval(ping);
  });
}

const LOOPBACK = new Set(['127.0.0.1', '::1', '::ffff:127.0.0.1']);
export const isLoopback = (req: IncomingMessage) => LOOPBACK.has(req.socket.remoteAddress ?? '');
const lanCanWrite = process.env.HUB_ALLOW_LAN === '1';

/** HUB_ALLOWED_HOSTS: extra names the Hub is reached by, e.g. a reverse proxy's domain */
const extraHosts = () =>
  (process.env.HUB_ALLOWED_HOSTS ?? '')
    .split(',')
    .map((h) => h.trim().toLowerCase())
    .filter(Boolean);

const nameOf = (host: string) => new URL(`http://${host}`).hostname.replace(/^\[|\]$/g, '').toLowerCase();

function hostAllowed(host: string): boolean {
  let name: string;
  try {
    name = nameOf(host);
  } catch {
    return false;
  }
  const self = hostname().toLowerCase();
  return isIP(name) !== 0 || name === 'localhost' || name === self || name === `${self}.local` || extraHosts().includes(name);
}

function originAllowed(origin: string, host: string | undefined): boolean {
  let url: URL;
  try {
    url = new URL(origin);
  } catch {
    return false;
  }
  // The scheme may differ behind an HTTPS proxy; a proxy that rewrites Host needs its name in HUB_ALLOWED_HOSTS
  return url.host === host || extraHosts().includes(url.hostname.toLowerCase());
}

/**
 * Same-origin policy hides responses from other sites but still lets them send simple requests,
 * and the Hub has no login. Rejects:
 * - a Host that is an unknown domain name: a site that points its own domain at this machine
 *   (DNS rebinding) would otherwise be same-origin with the Hub and could read files through it;
 * - changes sent by a page that isn't the Hub's own. Browsers always send Origin on those;
 *   the CLI and other programs send none.
 */
export function crossSite(req: IncomingMessage): Msg | null {
  const host = req.headers.host;
  if (host !== undefined && !hostAllowed(host)) return { key: 'error.badHost' };
  const origin = req.headers.origin;
  if ((req.method ?? 'GET') !== 'GET' && origin !== undefined && !originAllowed(origin, host)) return { key: 'error.foreignOrigin' };
  return null;
}

/** Returns false for anything outside /api so the caller can serve it. */
export async function handleApi(req: IncomingMessage, res: ServerResponse): Promise<boolean> {
  const url = new URL(req.url ?? '/', 'http://localhost');
  if (!url.pathname.startsWith('/api/')) return false;
  const method = req.method ?? 'GET';

  const refused = crossSite(req);
  if (refused) {
    sendError(res, 403, refused);
    return true;
  }
  // The API can start agents, which means running commands on this machine
  if (method !== 'GET' && !lanCanWrite && !isLoopback(req)) {
    sendError(res, 403, { key: 'error.lanReadOnly' });
    return true;
  }
  if (method === 'GET' && url.pathname === '/api/events') {
    openEvents(req, res);
    return true;
  }

  try {
    for (const [m, pattern, handler] of routes) {
      const match = m === method ? url.pathname.match(pattern) : null;
      if (!match) continue;
      const [status, body] = await handler(match.slice(1), req, url);
      send(res, status, body);
      return true;
    }
    sendError(res, 404, { key: 'error.noRoute', params: { route: `${method} ${url.pathname}` } });
  } catch (e) {
    if (e instanceof UserError) sendError(res, e.status, e.msg);
    else {
      console.error(e);
      sendError(res, 500, { key: 'error.internal' });
    }
  }
  return true;
}
