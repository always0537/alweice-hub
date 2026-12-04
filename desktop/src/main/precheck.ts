import { inApplications } from './location.ts';

export const NPM_INSTALLED_MAC = `The npm version of Alweice Hub (@alweice0537/alweice-hub) is installed on this computer. Only one kind can be installed.
- To use the desktop app: run \`alweice-hub stop\`, \`alweice-hub autostart off\` and \`npm uninstall -g @alweice0537/alweice-hub\`, then open Alweice Hub again.
- To keep the npm version: move Alweice Hub to the Trash.`;

export const NOT_INSTALLED_MAC = 'Move Alweice Hub to Applications, then open it from there.';

export const NOT_INSTALLED_LINUX = "Alweice Hub isn't installed yet. Run ./install.sh in the folder you downloaded, then open it from your applications menu.";

export type PrecheckInput = {
  platform: NodeJS.Platform;
  isPackaged: boolean;
  /** macOS: the .app bundle */
  appPath: string;
  home: string;
  /** The alweice-hub launcher inside this copy exists (install.sh writes it on Linux) */
  launcherExists: boolean;
  desktopJsonExists: boolean;
  /** Starts a login shell, so it is only called when the answer matters */
  npmInstalled: () => Promise<boolean>;
};

/**
 * Why this copy must not run, or null. Windows is only ever installed by Setup, which also checks for the npm
 * version; install.sh does the same on Linux. On macOS the first open is the install, so the app checks itself.
 */
export async function precheck(i: PrecheckInput): Promise<null | { message: string }> {
  if (!i.isPackaged || i.platform === 'win32') return null;
  if (i.platform === 'darwin') {
    // App Translocation runs an app opened from a dmg or Downloads from a random folder, which is not one of these
    if (!inApplications(i.appPath, i.home)) return { message: NOT_INSTALLED_MAC };
    if (!i.desktopJsonExists && (await i.npmInstalled())) return { message: NPM_INSTALLED_MAC };
    return null;
  }
  return i.launcherExists ? null : { message: NOT_INSTALLED_LINUX };
}

export type LoginSetupInput = {
  platform: NodeJS.Platform;
  isPackaged: boolean;
  appPath: string;
  port: number | null;
  launcher: string;
  home: string;
  register(app: string, port?: number): Promise<void>;
  addToPath(launcher: string, home: string): Promise<void>;
  log(text: string): void;
};

/**
 * The packaged macOS app has no installer: every start writes its login item (fixed content, so a moved app is
 * followed) and puts alweice-hub on PATH. Windows and Linux leave both to their installers. Failures do not stop the app.
 */
export async function loginSetup(i: LoginSetupInput): Promise<void> {
  if (!i.isPackaged || i.platform !== 'darwin') return;
  try {
    await (i.port === null ? i.register(i.appPath) : i.register(i.appPath, i.port));
  } catch (e) {
    i.log(`desktop app: could not write the login item: ${e instanceof Error ? e.message : String(e)}`);
  }
  try {
    await i.addToPath(i.launcher, i.home);
  } catch (e) {
    i.log(`desktop app: could not put alweice-hub on PATH: ${e instanceof Error ? e.message : String(e)}`);
  }
}
