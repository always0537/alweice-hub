import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { desktopLoginItem, execArgs, linuxFileName, macLabel, plist, plistArgs, portInArgs, windowsName } from './desktop-login-item.ts';
import { label } from './launchd.ts';
import { unitName } from './systemd.ts';
import { run } from './types.ts';
import { valueName } from './windows.ts';

const RUN_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run';

afterEach(() => vi.unstubAllEnvs());

describe('desktop login item names', () => {
  it('use HUB_SERVICE_NAME when set, unlike the npm names', () => {
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test-x');
    expect(windowsName()).toBe('alweice-hub-test-x-desktop');
    expect(macLabel()).toBe('com.alweice.alweice-hub-test-x.desktop');
    expect(linuxFileName()).toBe('alweice-hub-test-x.desktop');
    expect([windowsName(), macLabel()]).not.toContain(valueName());
    expect(macLabel()).not.toBe(label());
    expect(linuxFileName()).not.toBe(unitName());
  });

  it('use the real names otherwise, unlike the npm names', () => {
    vi.stubEnv('HUB_SERVICE_NAME', '');
    expect(windowsName()).toBe('AlweiceHubDesktop');
    expect(macLabel()).toBe('com.alweice.hub.desktop');
    expect(linuxFileName()).toBe('alweice-hub.desktop');
    expect(windowsName()).not.toBe(valueName());
    expect(macLabel()).not.toBe(label());
    expect(linuxFileName()).not.toBe(unitName());
  });
});

describe('desktop login item plist', () => {
  it('starts the app in the background in the Aqua session, without KeepAlive', () => {
    vi.stubEnv('HUB_SERVICE_NAME', '');
    expect(plist('/Applications/A&B Hub.app', 7801)).toBe(`<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.alweice.hub.desktop</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Applications/A&amp;B Hub.app/Contents/MacOS/Alweice Hub</string>
    <string>--background</string>
    <string>--port</string>
    <string>7801</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
`);
  });

  it('leaves out --port when none is given', () => {
    const text = plist('/Applications/Alweice Hub.app');
    expect(text).toContain('<string>/Applications/Alweice Hub.app/Contents/MacOS/Alweice Hub</string>\n    <string>--background</string>\n  </array>');
    expect(text).not.toContain('KeepAlive');
  });
});

describe('desktopLoginItem', () => {
  it('registers only on macOS', async () => {
    await expect(desktopLoginItem.register('/x', undefined, 'win32')).rejects.toThrow('only for macOS');
    await expect(desktopLoginItem.unregister('linux')).rejects.toThrow('only for macOS');
  });

  it.runIf(process.platform === 'win32')('reads the Run value under its own name', async () => {
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test-dli');
    const name = windowsName();
    expect(await desktopLoginItem.read()).toBe(false);
    try {
      await run('reg', ['add', RUN_KEY, '/v', name, '/t', 'REG_SZ', '/d', '"C:\\nowhere\\Alweice Hub.exe" "--background"', '/f'], { timeoutMs: 10000 });
      expect(await desktopLoginItem.read()).toBe(true);
    } finally {
      await run('reg', ['delete', RUN_KEY, '/v', name, '/f'], { timeoutMs: 10000 });
    }
    expect(await desktopLoginItem.read()).toBe(false);
  }, 30000);

  it.skipIf(process.platform === 'win32')('reads the plist or autostart file under a temporary home', async () => {
    const home = mkdtempSync(join(tmpdir(), 'alweice-hub-home-'));
    vi.stubEnv('HOME', home);
    vi.stubEnv('XDG_CONFIG_HOME', join(home, 'config'));
    expect(await desktopLoginItem.read('linux')).toBe(false);
    mkdirSync(join(home, 'config', 'autostart'), { recursive: true });
    writeFileSync(join(home, 'config', 'autostart', linuxFileName()), '[Desktop Entry]\n');
    expect(await desktopLoginItem.read('linux')).toBe(true);

    expect(await desktopLoginItem.read('darwin')).toBe(false);
    await desktopLoginItem.register('/Applications/Alweice Hub.app', 7801, 'darwin');
    expect(await desktopLoginItem.read('darwin')).toBe(true);
    await desktopLoginItem.unregister('darwin');
    expect(await desktopLoginItem.read('darwin')).toBe(false);
  });
});

describe('desktopLoginItem.port', () => {
  it('reads --port <n> from the arguments', () => {
    expect(portInArgs(['/app', '--background', '--port', '7801'])).toBe(7801);
    expect(portInArgs(['/app', '--background', '--no-sandbox', '--port', '7801'])).toBe(7801);
    expect(portInArgs(['/app', '--background'])).toBeNull();
    expect(portInArgs(['/app', '--port'])).toBeNull();
    expect(portInArgs(['/app', '--port', 'x'])).toBeNull();
    expect(portInArgs(['/app', '--port', '70000'])).toBeNull();
  });

  it('finds the arguments in a plist and an Exec= line', () => {
    const app = `/Applications/A&B <"Hub's">.app`;
    expect(plistArgs(plist(app, 7801))).toEqual([`${app}/Contents/MacOS/Alweice Hub`, '--background', '--port', '7801']);
    expect(plistArgs('<plist/>')).toEqual([]);
    expect(execArgs('[Desktop Entry]\nType=Application\nExec="/opt/alweice hub/alweice-hub-desktop" --background --no-sandbox --port 7801\n')).toEqual([
      '/opt/alweice hub/alweice-hub-desktop',
      '--background',
      '--no-sandbox',
      '--port',
      '7801',
    ]);
    expect(execArgs('[Desktop Entry]\r\nExec="/opt/a" --background\r\n')).toEqual(['/opt/a', '--background']);
    expect(execArgs('[Desktop Entry]\n')).toEqual([]);
  });

  it.runIf(process.platform === 'win32')('reads the port from the Run value', async () => {
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test-dli-port');
    const name = windowsName();
    const add = (data: string) => run('reg', ['add', RUN_KEY, '/v', name, '/t', 'REG_SZ', '/d', data, '/f'], { timeoutMs: 10000 });
    expect(await desktopLoginItem.port()).toBeNull();
    try {
      // The value the Setup writes with /PORT=7801, and without
      await add('"C:\\nowhere\\Alweice Hub.exe" "--background" "--port" "7801"');
      expect(await desktopLoginItem.port()).toBe(7801);
      await add('"C:\\nowhere\\Alweice Hub.exe" "--background"');
      expect(await desktopLoginItem.port()).toBeNull();
    } finally {
      await run('reg', ['delete', RUN_KEY, '/v', name, '/f'], { timeoutMs: 10000 });
    }
    expect(await desktopLoginItem.port()).toBeNull();
  }, 30000);

  it.skipIf(process.platform === 'win32')('reads the port from the plist or autostart file under a temporary home', async () => {
    const home = mkdtempSync(join(tmpdir(), 'alweice-hub-home-'));
    try {
      vi.stubEnv('HOME', home);
      vi.stubEnv('XDG_CONFIG_HOME', join(home, 'config'));
      expect(await desktopLoginItem.port('linux')).toBeNull();
      mkdirSync(join(home, 'config', 'autostart'), { recursive: true });
      const file = join(home, 'config', 'autostart', linuxFileName());
      writeFileSync(file, '[Desktop Entry]\nExec="/opt/alweice-hub/alweice-hub-desktop" --background --no-sandbox --port 7801\n');
      expect(await desktopLoginItem.port('linux')).toBe(7801);
      writeFileSync(file, '[Desktop Entry]\nExec="/opt/alweice-hub/alweice-hub-desktop" --background --no-sandbox\n');
      expect(await desktopLoginItem.port('linux')).toBeNull();

      expect(await desktopLoginItem.port('darwin')).toBeNull();
      await desktopLoginItem.register('/Applications/Alweice Hub.app', 7801, 'darwin');
      expect(await desktopLoginItem.port('darwin')).toBe(7801);
      await desktopLoginItem.register('/Applications/Alweice Hub.app', undefined, 'darwin');
      expect(await desktopLoginItem.port('darwin')).toBeNull();
      await desktopLoginItem.unregister('darwin');
      expect(await desktopLoginItem.port('darwin')).toBeNull();
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  });
});
