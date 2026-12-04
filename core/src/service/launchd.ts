import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { homedir, userInfo } from 'node:os';
import { dirname, join } from 'node:path';
import { DEFAULT_PORT, logFile, serviceName } from '../config.ts';
import { portArgs, run, runOk, stripTail, tailPort, T, type Launch, type ServiceManager } from './types.ts';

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

function programArguments(text: string): string[] | null {
  const array = /<key>ProgramArguments<\/key>\s*<array>([\s\S]*?)<\/array>/.exec(text);
  if (!array) return null;
  const args = [...array[1]!.matchAll(/<string>([\s\S]*?)<\/string>/g)].map((m) => unxml(m[1]!));
  return args;
}

/** The ProgramArguments, without the trailing `run [--port n]` */
export function parsePlist(text: string): string[] | null {
  const args = programArguments(text);
  return args && stripTail(args, 'run');
}

export function plistPort(text: string): number | null {
  const args = programArguments(text);
  return args && tailPort(args, DEFAULT_PORT);
}

async function readPlist(): Promise<string | null> {
  try {
    return await readFile(plistPath(), 'utf8');
  } catch {
    return null;
  }
}

const loaded = async () => (await run('launchctl', ['print', target()], T)).code === 0;

// bootstrap can fail for a moment right after bootout while launchd tears the old job down
async function bootstrap() {
  for (let attempt = 1; ; attempt++) {
    const r = await run('launchctl', ['bootstrap', domain(), plistPath()], T);
    if (r.code === 0) return;
    if (attempt === 5) throw new Error(`launchctl bootstrap failed: ${(r.stderr || r.stdout).trim()}`);
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

export const launchd: ServiceManager = {
  name: 'launchd',
  available: async () => true,
  async registered() {
    const text = await readPlist();
    return text === null ? null : parsePlist(text);
  },
  async registeredPort() {
    const text = await readPlist();
    return text === null ? null : plistPort(text);
  },
  // Only writes the plist: bootstrap would start it at once (RunAtLoad); launchd loads it at the next login
  async install(l, port) {
    await mkdir(dirname(plistPath()), { recursive: true });
    await mkdir(dirname(logFile()), { recursive: true });
    await writeFile(plistPath(), plist(l, port, logFile()));
  },
  async uninstall() {
    await run('launchctl', ['bootout', target()], T);
    await rm(plistPath(), { force: true });
  },
  // Only called while the core isn't running. A loaded job keeps the definition launchd read when it was
  // bootstrapped, so it is booted out first to pick up a plist that install rewrote.
  start: async () => {
    if (await loaded()) await run('launchctl', ['bootout', target()], T);
    await bootstrap();
    await runOk('launchctl', ['kickstart', target()], T);
  },
  // KeepAlive restarts it only after a failed exit; the core exits 0 on SIGTERM
  stop: () => runOk('launchctl', ['kill', 'SIGTERM', target()], T).then(() => {}),
};
