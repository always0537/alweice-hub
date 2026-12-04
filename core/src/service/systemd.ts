import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { DEFAULT_PORT, logFile, serviceName } from '../config.ts';
import { portArgs, run, runOk, stripTail, tailPort, T, type Launch, type ServiceManager } from './types.ts';

export const unitName = (): string => `${serviceName() ?? 'alweice-hub'}.service`;
const unitPath = () => join(process.env.XDG_CONFIG_HOME || join(homedir(), '.config'), 'systemd', 'user', unitName());

// systemd expands %-specifiers in every setting below, and $VARIABLES in ExecStart even inside quotes
const quote = (s: string) => `"${s.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/%/g, '%%')}"`;
const quoteExec = (s: string) => quote(s).replace(/\$/g, '$$$$');
const escapeLog = (s: string) => s.replace(/%/g, '%%');

export function unitFile(l: Launch, port: number, log: string): string {
  // A user service gets a minimal PATH; agents are found through the user's own
  const env = { ...l.env, PATH: l.path };
  return [
    '[Unit]',
    'Description=Alweice Hub',
    'After=network.target',
    // With RestartSec=3 the default limit (5 starts in 10s) never trips, so a broken command would restart all session
    'StartLimitIntervalSec=60',
    'StartLimitBurst=5',
    '',
    '[Service]',
    `ExecStart=${[...l.argv, 'run', ...portArgs(port, DEFAULT_PORT)].map(quoteExec).join(' ')}`,
    ...Object.entries(env).map(([k, v]) => `Environment=${quote(`${k}=${v}`)}`),
    `StandardOutput=append:${escapeLog(log)}`,
    `StandardError=append:${escapeLog(log)}`,
    'Restart=on-failure',
    'RestartSec=3',
    '',
    '[Install]',
    'WantedBy=default.target',
    '',
  ].join('\n');
}

function unquote(token: string): string {
  return token.slice(1, -1).replace(/%%|\$\$|\\(.)/g, (m, c: string | undefined) => (m === '%%' ? '%' : m === '$$' ? '$' : c!));
}

function execArgs(text: string): string[] | null {
  const line = text.split(/\r?\n/).find((l) => l.startsWith('ExecStart='));
  if (!line) return null;
  return [...line.slice('ExecStart='.length).matchAll(/"(?:[^"\\]|\\.)*"/g)].map((m) => unquote(m[0]));
}

/** The argv of ExecStart, without the trailing `run [--port n]` */
export function parseUnit(text: string): string[] | null {
  const args = execArgs(text);
  return args && stripTail(args, 'run');
}

export function unitPort(text: string): number | null {
  const args = execArgs(text);
  return args && tailPort(args, DEFAULT_PORT);
}

async function enabledUnit(): Promise<string | null> {
  let text: string;
  try {
    text = await readFile(unitPath(), 'utf8');
  } catch {
    return null;
  }
  return (await run('systemctl', ['--user', 'is-enabled', unitName()], T)).code === 0 ? text : null;
}

const systemctl = (...args: string[]) => runOk('systemctl', ['--user', ...args], T);

export const systemd: ServiceManager = {
  name: 'systemd',
  async available() {
    return (await run('systemctl', ['--user', 'show-environment'], T)).code === 0;
  },
  async registered() {
    const text = await enabledUnit();
    return text === null ? null : parseUnit(text);
  },
  async registeredPort() {
    const text = await enabledUnit();
    return text === null ? null : unitPort(text);
  },
  async install(l, port) {
    await mkdir(dirname(unitPath()), { recursive: true });
    await mkdir(dirname(logFile()), { recursive: true });
    await writeFile(unitPath(), unitFile(l, port, logFile()));
    await systemctl('daemon-reload');
    await systemctl('enable', unitName());
  },
  async uninstall() {
    await run('systemctl', ['--user', 'disable', '--now', unitName()], T);
    await rm(unitPath(), { force: true });
    await systemctl('daemon-reload');
  },
  start: () => systemctl('start', unitName()).then(() => {}),
  stop: () => systemctl('stop', unitName()).then(() => {}),
};

/** Without lingering, user services stop when the user's last session ends */
export async function lingering(): Promise<boolean | null> {
  const user = process.env.USER;
  if (!user) return null;
  const r = await run('loginctl', ['show-user', user, '--property=Linger', '--value'], T);
  return r.code === 0 ? r.stdout.trim() === 'yes' : null;
}
