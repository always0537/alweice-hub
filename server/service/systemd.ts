import { mkdir, rm, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { LOG_FILE } from '../config.ts';
import { run, runOk, type Launch, type ServiceManager } from './types.ts';

const UNIT = 'alweice-hub.service';
const unitPath = () => join(process.env.XDG_CONFIG_HOME || join(homedir(), '.config'), 'systemd', 'user', UNIT);

const quote = (s: string) => `"${s.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/%/g, '%%')}"`;

export function unitFile(l: Launch, logFile: string): string {
  return [
    '[Unit]',
    'Description=Alweice Agent Hub',
    'After=network.target',
    '',
    '[Service]',
    `ExecStart=${[l.node, l.cli, 'run', ...l.args].map(quote).join(' ')}`,
    // A user service gets a minimal PATH; agents are found through the user's own
    `Environment=${quote(`PATH=${l.path}`)}`,
    `StandardOutput=append:${logFile}`,
    `StandardError=append:${logFile}`,
    'Restart=on-failure',
    'RestartSec=3',
    '',
    '[Install]',
    'WantedBy=default.target',
    '',
  ].join('\n');
}

const systemctl = (...args: string[]) => runOk('systemctl', ['--user', ...args]);

export const systemd: ServiceManager = {
  name: 'systemd',
  async available() {
    const r = await run('systemctl', ['--user', 'show-environment']);
    return r.code === 0;
  },
  async installed() {
    const r = await run('systemctl', ['--user', 'is-enabled', UNIT]);
    return r.code === 0;
  },
  async install(l) {
    await mkdir(join(unitPath(), '..'), { recursive: true });
    await mkdir(join(LOG_FILE, '..'), { recursive: true });
    await writeFile(unitPath(), unitFile(l, LOG_FILE));
    await systemctl('daemon-reload');
    await systemctl('enable', UNIT);
    await systemctl('restart', UNIT);
  },
  async uninstall() {
    await run('systemctl', ['--user', 'disable', '--now', UNIT]);
    await rm(unitPath(), { force: true });
    await systemctl('daemon-reload');
  },
  start: () => systemctl('start', UNIT).then(() => {}),
  stop: () => systemctl('stop', UNIT).then(() => {}),
};

/** Without lingering, user services stop when the user's last session ends */
export async function lingering(): Promise<boolean | null> {
  const user = process.env.USER;
  if (!user) return null;
  const r = await run('loginctl', ['show-user', user, '--property=Linger', '--value']);
  return r.code === 0 ? r.stdout.trim() === 'yes' : null;
}
