import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { DEFAULT_PORT, logFile, serviceName } from '../config.ts';
import { portArgs, run, runOk, stripTail, type Launch, type ServiceManager } from './types.ts';

export const unitName = (): string => `${serviceName() ?? 'alweice-hub'}.service`;
const unitPath = () => join(process.env.XDG_CONFIG_HOME || join(homedir(), '.config'), 'systemd', 'user', unitName());

const quote = (s: string) => `"${s.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/%/g, '%%')}"`;

export function unitFile(l: Launch, port: number, log: string): string {
  // A user service gets a minimal PATH; agents are found through the user's own
  const env = { ...l.env, PATH: l.path };
  return [
    '[Unit]',
    'Description=Alweice Hub',
    'After=network.target',
    '',
    '[Service]',
    `ExecStart=${[...l.argv, 'run', ...portArgs(port, DEFAULT_PORT)].map(quote).join(' ')}`,
    ...Object.entries(env).map(([k, v]) => `Environment=${quote(`${k}=${v}`)}`),
    `StandardOutput=append:${log}`,
    `StandardError=append:${log}`,
    'Restart=on-failure',
    'RestartSec=3',
    '',
    '[Install]',
    'WantedBy=default.target',
    '',
  ].join('\n');
}

function unquote(token: string): string {
  return token.slice(1, -1).replace(/%%|\\(.)/g, (m, c: string | undefined) => (m === '%%' ? '%' : c!));
}

/** The argv of ExecStart, without the trailing `run [--port n]` */
export function parseUnit(text: string): string[] | null {
  const line = text.split(/\r?\n/).find((l) => l.startsWith('ExecStart='));
  if (!line) return null;
  const tokens = [...line.slice('ExecStart='.length).matchAll(/"(?:[^"\\]|\\.)*"/g)].map((m) => unquote(m[0]));
  return stripTail(tokens, 'run');
}

const systemctl = (...args: string[]) => runOk('systemctl', ['--user', ...args]);

export const systemd: ServiceManager = {
  name: 'systemd',
  async available() {
    return (await run('systemctl', ['--user', 'show-environment'])).code === 0;
  },
  async registered() {
    let text: string;
    try {
      text = await readFile(unitPath(), 'utf8');
    } catch {
      return null;
    }
    if ((await run('systemctl', ['--user', 'is-enabled', unitName()])).code !== 0) return null;
    return parseUnit(text);
  },
  async install(l, port) {
    await mkdir(dirname(unitPath()), { recursive: true });
    await mkdir(dirname(logFile()), { recursive: true });
    await writeFile(unitPath(), unitFile(l, port, logFile()));
    await systemctl('daemon-reload');
    await systemctl('enable', unitName());
  },
  async uninstall() {
    await run('systemctl', ['--user', 'disable', '--now', unitName()]);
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
  const r = await run('loginctl', ['show-user', user, '--property=Linger', '--value']);
  return r.code === 0 ? r.stdout.trim() === 'yes' : null;
}
