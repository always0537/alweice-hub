import { existsSync } from 'node:fs';
import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join, posix } from 'node:path';
import { DEFAULT_PORT, serviceName } from '../config.ts';
import { BACKGROUND_FLAG } from '../launch.ts';
import { xml } from './launchd.ts';
import { portArgs } from './types.ts';
import { readRunValue, splitCommandLine } from './windows.ts';

/** The desktop app's login item has its own name on every platform, so it is never mistaken for the npm package's */
export const windowsName = (): string => {
  const name = serviceName();
  return name ? `${name}-desktop` : 'AlweiceHubDesktop';
};

export const macLabel = (): string => {
  const name = serviceName();
  return name ? `com.alweice.${name}.desktop` : 'com.alweice.hub.desktop';
};

export const linuxFileName = (): string => `${serviceName() ?? 'alweice-hub'}.desktop`;

const macPlistPath = () => join(homedir(), 'Library', 'LaunchAgents', `${macLabel()}.plist`);
const linuxFilePath = () => join(process.env.XDG_CONFIG_HOME || join(homedir(), '.config'), 'autostart', linuxFileName());

/** app is the .app bundle, e.g. /Applications/Alweice Hub.app */
export function plist(app: string, port?: number): string {
  const argv = [posix.join(app, 'Contents', 'MacOS', 'Alweice Hub'), BACKGROUND_FLAG, ...(port === undefined ? [] : portArgs(port, DEFAULT_PORT))];
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${xml(macLabel())}</string>
  <key>ProgramArguments</key>
  <array>
${argv.map((a) => `    <string>${xml(a)}</string>`).join('\n')}
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
`;
}

const MAC_ONLY = 'register is only for macOS; the installer writes it elsewhere';

export const desktopLoginItem = {
  /** Whether the desktop app's login item exists */
  async read(platform: NodeJS.Platform = process.platform): Promise<boolean> {
    if (platform === 'win32') return (await readRunValue(windowsName())) !== null;
    return existsSync(platform === 'darwin' ? macPlistPath() : linuxFilePath());
  },

  // Only writes the file: launchd loads it at the next login. Bootstrapping it now would start a second
  // app, and booting it out would end the app when the app itself is this job.
  async register(app: string, port?: number, platform: NodeJS.Platform = process.platform): Promise<void> {
    if (platform !== 'darwin') throw new Error(MAC_ONLY);
    await mkdir(dirname(macPlistPath()), { recursive: true });
    await writeFile(macPlistPath(), plist(app, port));
  },

  async unregister(platform: NodeJS.Platform = process.platform): Promise<void> {
    if (platform !== 'darwin') throw new Error(MAC_ONLY);
    await rm(macPlistPath(), { force: true });
  },

  /** The `--port <n>` the login item starts the app with, or null when it has none or there is no login item */
  async port(platform: NodeJS.Platform = process.platform): Promise<number | null> {
    if (platform === 'win32') {
      const value = await readRunValue(windowsName());
      return value === null ? null : portInArgs(splitCommandLine(value));
    }
    let text: string;
    try {
      text = await readFile(platform === 'darwin' ? macPlistPath() : linuxFilePath(), 'utf8');
    } catch {
      return null;
    }
    return portInArgs(platform === 'darwin' ? plistArgs(text) : execArgs(text));
  },
};

export function portInArgs(args: string[]): number | null {
  const at = args.indexOf('--port');
  const value = at === -1 ? undefined : args[at + 1];
  if (value === undefined || !/^\d+$/.test(value)) return null;
  const port = Number(value);
  return port >= 1 && port <= 65535 ? port : null;
}

/** The ProgramArguments strings of a plist; `--port` and digits never need XML escapes */
export function plistArgs(text: string): string[] {
  const array = /<key>ProgramArguments<\/key>\s*<array>([\s\S]*?)<\/array>/.exec(text)?.[1] ?? '';
  return [...array.matchAll(/<string>([^<]*)<\/string>/g)].map((m) => m[1]!);
}

/** The arguments on the Exec= line of a .desktop file */
export function execArgs(text: string): string[] {
  const line = text.split(/\r?\n/).find((l) => l.startsWith('Exec='));
  return line === undefined ? [] : splitCommandLine(line.slice('Exec='.length));
}
