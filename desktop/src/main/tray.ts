import { execFile } from 'node:child_process';
import { app, Menu, nativeImage, nativeTheme, Tray } from 'electron';
import { assetPath, lightTaskbar, menuTemplate, THEME_KEY, themeRereader, TOOLTIP, trayIcon, type MenuUpdate } from './tray-menu.ts';

const REG_MS = 5000;

function readLightTaskbar(): Promise<boolean> {
  return new Promise((resolve) =>
    execFile('reg', ['query', THEME_KEY, '/v', 'SystemUsesLightTheme'], { windowsHide: true, timeout: REG_MS }, (err, stdout) =>
      resolve(err ? false : lightTaskbar(String(stdout))),
    ),
  );
}

export const asset = (name: string): string =>
  assetPath(name, { isPackaged: app.isPackaged, resourcesPath: process.resourcesPath, appPath: app.getAppPath() });

export type TrayHandle = {
  remove(): void;
  /** Rebuilds the menu with or without the update item; the icon stays the same */
  setUpdate(update?: MenuUpdate): void;
};

/** The tray icon and its menu; throws when the platform can't make one */
export function createTray(h: { open: () => void; quit: () => void; update: () => void; log: (text: string) => void }): TrayHandle {
  const windows = process.platform === 'win32';
  const image = (light: boolean) => nativeImage.createFromPath(asset(`tray/${trayIcon(process.platform, light)}`));
  // Without a GUID: Windows remembers the icon by the executable's path, which Setup never changes
  const tray = new Tray(image(false));
  tray.setToolTip(TOOLTIP);
  const build = (update?: MenuUpdate) => Menu.buildFromTemplate(menuTemplate({ open: h.open, quit: h.quit, update: h.update }, update));
  let menu = build();

  if (!windows) {
    // macOS and Linux: a click opens the menu. Linux's AppIndicator only picks up a menu set again, not a changed item
    tray.setContextMenu(menu);
    return {
      remove: () => tray.destroy(),
      setUpdate: (update) => {
        menu = build(update);
        tray.setContextMenu(menu);
      },
    };
  }

  let removed = false;
  let reads = 0;
  let shown = '';
  const refresh = async () => {
    const n = ++reads;
    const light = await readLightTaskbar();
    // An older read that finishes late must not undo a newer one
    if (removed || n !== reads) return;
    const file = trayIcon(process.platform, light);
    if (file === shown) return;
    shown = file;
    tray.setImage(image(light));
    h.log(`desktop app: tray icon ${file}`);
  };
  void refresh();
  const rereader = themeRereader(() => void refresh(), { set: setTimeout, clear: (t) => clearTimeout(t as NodeJS.Timeout) });
  const onTheme = () => rereader.changed();
  nativeTheme.on('updated', onTheme);
  tray.on('double-click', () => h.open());
  tray.on('right-click', () => {
    void refresh();
    tray.popUpContextMenu(menu);
  });
  return {
    // The right-click handler pops up whatever menu is current
    setUpdate: (update) => {
      menu = build(update);
    },
    remove: () => {
      removed = true;
      rereader.stop();
      nativeTheme.off('updated', onTheme);
      tray.destroy();
    },
  };
}
