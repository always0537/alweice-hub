import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { assetPath, lightTaskbar, menuTemplate, trayIcon } from './tray-menu.ts';

describe('trayIcon', () => {
  it('uses the colour icon on a light Windows taskbar and the white one on a dark one', () => {
    expect(trayIcon('win32', true)).toBe('win-color.ico');
    expect(trayIcon('win32', false)).toBe('win-white.ico');
  });

  it('uses a template image on macOS and the small icon on Linux', () => {
    expect(trayIcon('darwin', true)).toBe('trayTemplate.png');
    expect(trayIcon('darwin', false)).toBe('trayTemplate.png');
    expect(trayIcon('linux', false)).toBe('linux.png');
  });
});

describe('menuTemplate', () => {
  it('has Open Alweice Hub and Quit and nothing else', () => {
    const calls: string[] = [];
    const items = menuTemplate({ open: () => calls.push('open'), quit: () => calls.push('quit') });
    expect(items.map((i) => ('label' in i ? i.label : i.type))).toEqual(['Open Alweice Hub', 'separator', 'Quit']);
    for (const i of items) if ('click' in i) i.click();
    // Quit goes straight to quitting, without asking first
    expect(calls).toEqual(['open', 'quit']);
  });
});

describe('lightTaskbar', () => {
  const out = (v: string) => `\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\r\n    SystemUsesLightTheme    REG_DWORD    ${v}\r\n\r\n`;

  it('reads 0x1 as light and 0x0 as dark', () => {
    expect(lightTaskbar(out('0x1'))).toBe(true);
    expect(lightTaskbar(out('0x0'))).toBe(false);
  });

  it('counts anything it cannot read as dark', () => {
    expect(lightTaskbar('')).toBe(false);
    expect(lightTaskbar('ERROR: The system was unable to find the specified registry key or value.')).toBe(false);
  });
});

describe('assetPath', () => {
  it('finds images next to the resources when packaged and in desktop/resources otherwise', () => {
    const at = { resourcesPath: join('/app', 'resources'), appPath: join('/repo', 'desktop') };
    expect(assetPath('tray/linux.png', { ...at, isPackaged: true })).toBe(join('/app', 'resources', 'tray', 'linux.png'));
    expect(assetPath('icon.png', { ...at, isPackaged: false })).toBe(join('/repo', 'desktop', 'resources', 'icon.png'));
  });
});
