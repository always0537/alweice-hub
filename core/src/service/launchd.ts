import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { homedir, userInfo } from 'node:os';
import { dirname, join } from 'node:path';
import { DEFAULT_PORT, logFile, serviceName } from '../config.ts';
import { portArgs, run, runOk, stripTail, type Launch, type ServiceManager } from './types.ts';

export const label = (): string => {
  const name = serviceName();
  return name ? `com.alweice.${name}` : 'com.alweice.hub';
};
const plistPath = () => join(homedir(), 'Library', 'LaunchAgents', `${label()}.plist`);
const domain = () => `gui/${userInfo().uid}`;
const target = () => `${domain()}/${label()}`;

const xml = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const unxml = (s: string) => s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');

export function plist(l: Launch, port: number, log: string): string {
  const args = [...l.argv, 'run', ...portArgs(port, DEFAULT_PORT)].map((a) => `    <string>${xml(a)}</string>`).join('\n');
  const env = Object.entries({ ...l.env, PATH: l.path })
    .map(([k, v]) => `    <key>${xml(k)}</key>\n    <string>${xml(v)}</string>`)
    .join('\n');
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${xml(label())}</string>
  <key>ProgramArguments</key>
  <array>
${args}
  </array>
  <key>EnvironmentVariables</key>
  <dict>
${env}
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>${xml(log)}</string>
  <key>StandardErrorPath</key>
  <string>${xml(log)}</string>
</dict>
</plist>
`;
}

/** The ProgramArguments, without the trailing `run [--port n]` */
export function parsePlist(text: string): string[] | null {
  const array = /<key>ProgramArguments<\/key>\s*<array>([\s\S]*?)<\/array>/.exec(text);
  if (!array) return null;
  const args = [...array[1]!.matchAll(/<string>([\s\S]*?)<\/string>/g)].map((m) => unxml(m[1]!));
  return stripTail(args, 'run');
}

const loaded = async () => (await run('launchctl', ['print', target()])).code === 0;

export const launchd: ServiceManager = {
  name: 'launchd',
  available: async () => true,
  async registered() {
    try {
      return parsePlist(await readFile(plistPath(), 'utf8'));
    } catch {
      return null;
    }
  },
  // Only writes the plist: bootstrap would start it at once (RunAtLoad); launchd loads it at the next login
  async install(l, port) {
    await mkdir(dirname(plistPath()), { recursive: true });
    await mkdir(dirname(logFile()), { recursive: true });
    await writeFile(plistPath(), plist(l, port, logFile()));
  },
  async uninstall() {
    await run('launchctl', ['bootout', target()]);
    await rm(plistPath(), { force: true });
  },
  start: async () => {
    if (!(await loaded())) await runOk('launchctl', ['bootstrap', domain(), plistPath()]);
    await runOk('launchctl', ['kickstart', target()]);
  },
  // KeepAlive restarts it only after a failed exit; the core exits 0 on SIGTERM
  stop: () => runOk('launchctl', ['kill', 'SIGTERM', target()]).then(() => {}),
};
