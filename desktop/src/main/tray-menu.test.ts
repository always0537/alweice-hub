import { join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { assetPath, lightTaskbar, menuTemplate, THEME_REREAD_MS, themeRereader, trayIcon } from './tray-menu.ts';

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

  const labels = (items: ReturnType<typeof menuTemplate>) => items.map((i) => ('label' in i ? i.label : i.type));
  const h = (calls: string[]) => ({ open: () => calls.push('open'), quit: () => calls.push('quit'), update: () => calls.push('update') });

  it('adds Update to v<version> second while a version is available, and it starts the update', () => {
    const calls: string[] = [];
    const items = menuTemplate(h(calls), { version: '0.3.0', phase: 'available' });
    expect(labels(items)).toEqual(['Open Alweice Hub', 'Update to v0.3.0', 'separator', 'Quit']);
    const item = items[1]!;
    if ('click' in item) item.click();
    expect(calls).toEqual(['update']);
    expect('enabled' in item ? item.enabled : undefined).toBeUndefined();
  });

  it('shows Downloading v<version>… greyed out while the update runs', () => {
    const calls: string[] = [];
    const items = menuTemplate(h(calls), { version: '0.3.0', phase: 'downloading' });
    expect(labels(items)).toEqual(['Open Alweice Hub', 'Downloading v0.3.0…', 'separator', 'Quit']);
    expect(items[1]).toMatchObject({ enabled: false });
    const item = items[1]!;
    if ('click' in item) item.click();
    expect(calls).toEqual([]);
  });

  it('keeps Update to v<version> clickable after a failed update', () => {
    const calls: string[] = [];
    const items = menuTemplate(h(calls), { version: '0.3.0', phase: 'failed' });
    expect(labels(items)).toEqual(['Open Alweice Hub', 'Update to v0.3.0', 'separator', 'Quit']);
    const item = items[1]!;
    if ('click' in item) item.click();
    expect(calls).toEqual(['update']);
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

describe('themeRereader', () => {
  afterEach(() => vi.useRealTimers());

  const make = () => {
    vi.useFakeTimers();
    const reads: number[] = [];
    const r = themeRereader(() => reads.push(Date.now()), { set: (f, ms) => setTimeout(f, ms), clear: (t) => clearTimeout(t as NodeJS.Timeout) });
    return { r, reads, start: Date.now() };
  };

  it('reads at once and again after 1 and 3 seconds, then stops', () => {
    const { r, reads, start } = make();
    r.changed();
    vi.advanceTimersByTime(60000);
    expect(reads.map((t) => t - start)).toEqual([0, ...THEME_REREAD_MS]);
    expect(THEME_REREAD_MS).toEqual([1000, 3000]);
  });

  it('starts over on a newer change instead of piling up reads', () => {
    const { r, reads, start } = make();
    r.changed();
    vi.advanceTimersByTime(500);
    r.changed();
    vi.advanceTimersByTime(60000);
    expect(reads.map((t) => t - start)).toEqual([0, 500, 1500, 3500]);
  });

  it('reads nothing more after stop', () => {
    const { r, reads } = make();
    r.changed();
    r.stop();
    vi.advanceTimersByTime(60000);
    expect(reads).toHaveLength(1);
  });
});
