import type { IncomingMessage } from 'node:http';
import { isIP } from 'node:net';
import { hostname } from 'node:os';

const LOOPBACK = new Set(['127.0.0.1', '::1', '::ffff:127.0.0.1']);
export const isLoopback = (req: IncomingMessage): boolean => LOOPBACK.has(req.socket.remoteAddress ?? '');

const nameOf = (host: string) => new URL(`http://${host}`).hostname.replace(/^\[|\]$/g, '').toLowerCase();

function hostAllowed(host: string): boolean {
  let name: string;
  try {
    name = nameOf(host);
  } catch {
    return false;
  }
  const self = hostname().toLowerCase();
  return isIP(name) !== 0 || name === 'localhost' || name === self || name === `${self}.local`;
}

function originAllowed(origin: string, host: string | undefined): boolean {
  try {
    return new URL(origin).host === host;
  } catch {
    return false;
  }
}

/**
 * True when a request must be refused. Same-origin policy hides responses from other sites but
 * still lets them send simple requests, and the core has no login. Rejects:
 * - a Host that is an unknown domain name: a site that points its own domain at this machine
 *   (DNS rebinding) would otherwise be same-origin with the core;
 * - changes sent by another site's page. Browsers always send Origin on those; the CLI sends none.
 */
export function crossSite(req: IncomingMessage): boolean {
  const host = req.headers.host;
  if (host !== undefined && !hostAllowed(host)) return true;
  const origin = req.headers.origin;
  return (req.method ?? 'GET') !== 'GET' && origin !== undefined && !originAllowed(origin, host);
}
