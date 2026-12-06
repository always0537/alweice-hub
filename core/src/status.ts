import { DEFAULT_HOST, dataDir, logFile } from './config.ts';
import { sameLaunch, selfLaunch } from './launch.ts';
import { probe } from './probe.ts';
import { isNewer } from './semver.ts';
import { lingering, serviceManager } from './service/index.ts';
import { API, VERSION } from './version.ts';

export type StatusJson = {
  version: string;
  api: number;
  port: number;
  state: 'running' | 'stopped' | 'foreign';
  runningVersion?: string;
  runningApi?: number;
  pid?: number;
  /** The running core's executable: node, or the desktop app */
  runningExecPath?: string;
  manager: string;
  autostart: boolean | null;
  linger: boolean | null;
  launcher: string[] | null;
  dataDir: string;
  log: string;
};

export const url = (port: number): string => `http://${DEFAULT_HOST}:${port}`;

export async function getStatus(port: number): Promise<StatusJson> {
  const manager = serviceManager();
  const [p, available] = await Promise.all([probe(port), manager.available()]);
  const launcher = available ? await manager.registered() : null;
  const autostart = available ? launcher !== null : null;
  const linger = process.platform === 'linux' && autostart ? await lingering() : null;
  return {
    version: VERSION,
    api: API,
    port,
    state: p.state,
    ...(p.state === 'running' ? { runningVersion: p.version, runningApi: p.api, pid: p.pid, ...(p.execPath ? { runningExecPath: p.execPath } : {}) } : {}),
    manager: manager.name,
    autostart,
    linger,
    launcher,
    dataDir: dataDir(),
    log: logFile(),
  };
}

const INDENT = '           ';

/** latest is the version the last update check found */
export function formatStatus(s: StatusJson, self: readonly string[] = selfLaunch().argv, latest: string | null = null): string {
  const lines = [`Alweice Hub ${s.version}`];
  if (s.state === 'running') {
    lines.push(`Running:   yes, pid ${s.pid}, ${url(s.port)}`);
    if (s.runningVersion !== s.version && sameLaunch(s.launcher, self)) {
      lines.push(`${INDENT}Running ${s.runningVersion}; run alweice-hub restart to use ${s.version}`);
    }
  } else {
    lines.push(`Running:   ${s.state === 'stopped' ? 'no' : `no, port ${s.port} is used by another program`}`);
  }
  if (latest !== null && isNewer(latest, s.version)) {
    lines.push(`Update:    ${latest} is available. Run npm i -g @alweice0537/alweice-hub@latest, then alweice-hub restart`);
  }
  lines.push(`At login:  ${s.autostart === null ? `unavailable (no ${s.manager})` : s.autostart ? `yes (${s.manager})` : 'no'}`);
  if (s.linger === false) lines.push(`${INDENT}Stops when you log out. To keep it running: loginctl enable-linger`);
  lines.push(`Data:      ${s.dataDir}`);
  lines.push(`Log:       ${s.log}`);
  return lines.join('\n');
}
