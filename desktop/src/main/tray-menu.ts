import { join } from 'node:path';

export const TOOLTIP = 'Alweice Hub';

/** The tray image under resources/tray for this platform and, on Windows, the taskbar's theme */
export function trayIcon(platform: NodeJS.Platform, lightTaskbar: boolean): string {
  if (platform === 'win32') return lightTaskbar ? 'win-color.ico' : 'win-white.ico';
  // A template image: macOS colours it to match the menu bar
  if (platform === 'darwin') return 'trayTemplate.png';
  return 'linux.png';
}

export type MenuItem = { label: string; click: () => void; enabled?: boolean } | { type: 'separator' };

export type MenuUpdate = { version: string; phase: 'available' | 'downloading' | 'failed' };

/** Open Alweice Hub, the update item while there is a newer version, and Quit; Quit does not ask first */
export function menuTemplate(h: { open: () => void; quit: () => void; update?: () => void }, update?: MenuUpdate): MenuItem[] {
  const items: MenuItem[] = [{ label: 'Open Alweice Hub', click: h.open }];
  if (update?.phase === 'downloading') items.push({ label: `Downloading v${update.version}…`, click: () => {}, enabled: false });
  else if (update) items.push({ label: `Update to v${update.version}`, click: () => h.update?.() });
  items.push({ type: 'separator' }, { label: 'Quit', click: h.quit });
  return items;
}

export const THEME_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize';

/** `reg query <THEME_KEY> /v SystemUsesLightTheme` output: true for a light taskbar; anything unreadable counts as dark */
export function lightTaskbar(regOutput: string): boolean {
  const m = /SystemUsesLightTheme\s+REG_DWORD\s+0x([0-9a-f]+)/i.exec(regOutput);
  return m !== null && parseInt(m[1]!, 16) === 1;
}

/**
 * Measured on Windows 11: nativeTheme's `updated` fires only when AppsUseLightTheme changes, at once. When
 * SystemUsesLightTheme (the taskbar) is written after it, the read at the event still sees the old value and no
 * further event comes. So each event reads now and once more after each of these delays.
 */
export const THEME_REREAD_MS = [1000, 3000];

/** Returns the handler for a theme change: reads at once and at each delay, starting over on a newer change */
export function themeRereader(
  read: () => void,
  timers: { set(f: () => void, ms: number): unknown; clear(t: unknown): void },
  delays: readonly number[] = THEME_REREAD_MS,
): { changed(): void; stop(): void } {
  let pending: unknown[] = [];
  const stop = () => {
    for (const t of pending) timers.clear(t);
    pending = [];
  };
  return {
    changed() {
      stop();
      read();
      pending = delays.map((ms) => timers.set(read, ms));
    },
    stop,
  };
}

/** Where an image from desktop/resources is at run time: next to the app's resources when packaged */
export function assetPath(name: string, at: { isPackaged: boolean; resourcesPath: string; appPath: string }): string {
  return at.isPackaged ? join(at.resourcesPath, name) : join(at.appPath, 'resources', name);
}
