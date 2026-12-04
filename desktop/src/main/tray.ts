import { execFile } from 'node:child_process';
import { app, Menu, nativeImage, nativeTheme, Tray } from 'electron';
import { assetPath, lightTaskbar, menuTemplate, THEME_KEY, TOOLTIP, trayIcon } from './tray-menu.ts';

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

/** The tray icon and its menu; throws when the platform can't make one */
export function createTray(h: { open: () => void; quit: () => void }): { remove(): void } {
  const windows = process.platform === 'win32';
  const image = (light: boolean) => nativeImage.createFromPath(asset(`tray/${trayIcon(process.platform, light)}`));
  // Without a GUID: Windows remembers the icon by the executable's path, which Setup never changes
  const tray = new Tray(image(false));
  tray.setToolTip(TOOLTIP);
  const menu = Menu.buildFromTemplate(menuTemplate({ open: h.open, quit: h.quit }));

  if (!windows) {
    // macOS and Linux: a click opens the menu
    tray.setContextMenu(menu);
    return { remove: () => tray.destroy() };
  }

  let removed = false;
  const refresh = async () => {
    const light = await readLightTaskbar();
    if (!removed) tray.setImage(image(light));
  };
  void refresh();
  const onTheme = () => void refresh();
  nativeTheme.on('updated', onTheme);
  tray.on('double-click', () => h.open());
  tray.on('right-click', () => {
    void refresh();
    tray.popUpContextMenu(menu);
  });
  return {
    remove: () => {
      removed = true;
      nativeTheme.off('updated', onTheme);
      tray.destroy();
    },
  };
}
