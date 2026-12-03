import { join } from 'node:path';

export interface Core {
  node: string;
  cli: string;
}

export interface Where {
  packaged: boolean;
  platform: NodeJS.Platform;
  home: string;
  localAppData: string;
  repo: string;
}

/** Where the installer puts the core; in development, the repo's own CLI on the PATH's node */
export function coreRoot(w: Where): string {
  if (!w.packaged) return w.repo;
  if (w.platform === 'win32') return join(w.localAppData, 'Programs', 'AlweiceHub');
  return join(w.home, '.local', 'share', 'alweice-hub');
}

export function locateCore(w: Where): Core {
  const root = coreRoot(w);
  if (!w.packaged) return { node: 'node', cli: join(root, 'server', 'cli.ts') };
  const node = w.platform === 'win32' ? join(root, 'runtime', 'node.exe') : join(root, 'runtime', 'bin', 'node');
  return { node, cli: join(root, 'app', 'server', 'cli.ts') };
}

export function portArg(argv: string[]): number {
  const i = argv.indexOf('--port');
  const port = i >= 0 ? Number(argv[i + 1]) : 7800;
  return Number.isInteger(port) && port > 0 && port < 65536 ? port : 7800;
}

const escape = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

export function errorPage(title: string, detail: string): string {
  const html = `<!DOCTYPE html><meta charset="utf-8"><title>Alweice Agent Hub</title>
<body style="font:14px system-ui,sans-serif;background:#272822;color:#f8f8f2;padding:32px;margin:0">
<h1 style="font-size:18px;margin:0 0 16px">${escape(title)}</h1>
<pre style="white-space:pre-wrap;font:13px ui-monospace,monospace;color:#cfcfc2">${escape(detail)}</pre>`;
  return `data:text/html;charset=utf-8,${encodeURIComponent(html)}`;
}

export const logFile = (env: NodeJS.ProcessEnv, home: string) => join(env.HUB_DATA_DIR || join(home, '.alweice-agent-hub'), 'logs', 'hub.log');
