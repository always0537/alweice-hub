import { mkdir, rm, writeFile } from 'node:fs/promises';
import { homedir, userInfo } from 'node:os';
import { join } from 'node:path';
import { LOG_FILE } from '../config.ts';
import { run, runOk, type Launch, type ServiceManager } from './types.ts';

const LABEL = 'com.alweice.hub';
const plistPath = () => join(homedir(), 'Library', 'LaunchAgents', `${LABEL}.plist`);
const domain = () => `gui/${userInfo().uid}`;
const target = () => `${domain()}/${LABEL}`;

const xml = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

export function plist(l: Launch, logFile: string): string {
  const args = [l.node, l.cli, 'run', ...l.args].map((a) => `    <string>${xml(a)}</string>`).join('\n');
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${LABEL}</string>
  <key>ProgramArguments</key>
  <array>
${args}
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>${xml(l.path)}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>${xml(logFile)}</string>
  <key>StandardErrorPath</key>
  <string>${xml(logFile)}</string>
</dict>
</plist>
`;
}

export const launchd: ServiceManager = {
  name: 'launchd',
  available: async () => true,
  async installed() {
    return (await run('launchctl', ['print', target()])).code === 0;
  },
  async install(l) {
    await run('launchctl', ['bootout', target()]);
    await mkdir(join(plistPath(), '..'), { recursive: true });
    await mkdir(join(LOG_FILE, '..'), { recursive: true });
    await writeFile(plistPath(), plist(l, LOG_FILE));
    await runOk('launchctl', ['bootstrap', domain(), plistPath()]);
  },
  async uninstall() {
    await run('launchctl', ['bootout', target()]);
    await rm(plistPath(), { force: true });
  },
  start: () => runOk('launchctl', ['kickstart', target()]).then(() => {}),
  // KeepAlive restarts it only after a failed exit; the Hub exits 0 on SIGTERM
  stop: () => runOk('launchctl', ['kill', 'SIGTERM', target()]).then(() => {}),
};
