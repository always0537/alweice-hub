import { existsSync } from 'node:fs';
import { mkdir, rm, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join, posix } from 'node:path';
import { DEFAULT_PORT, serviceName } from '../config.ts';
import { BACKGROUND_FLAG } from '../launch.ts';
import { xml } from './launchd.ts';
import { portArgs } from './types.ts';
import { readRunValue } from './windows.ts';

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
};
