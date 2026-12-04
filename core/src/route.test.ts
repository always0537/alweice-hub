import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { freePort } from '../test/helpers.ts';
import { main } from './commands.ts';
import { desktopFilePath, removeDesktopFile, writeDesktopFile } from './desktop-file.ts';
import { probe } from './probe.ts';
import { route } from './route.ts';
import { serviceManager } from './service/index.ts';

const npm = { platform: process.platform, execPath: process.execPath, electron: false };
const app = join(mkdtempSync(join(tmpdir(), 'alweice-hub-app-')), 'Alweice Hub.exe');
writeFileSync(app, '');

beforeEach(() => vi.spyOn(console, 'error').mockImplementation(() => {}));
afterEach(() => {
  removeDesktopFile();
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

describe('route', () => {
  it('is the desktop copy under Electron, whatever desktop.json says', () => {
    expect(route({ electron: true })).toBe('desktop');
    writeDesktopFile({ app });
    expect(route({ electron: true })).toBe('desktop');
  });

  it('refuses next to an installed desktop app', () => {
    writeDesktopFile({ app });
    expect(route(npm)).toBe('npm-refuse');
    expect(existsSync(desktopFilePath())).toBe(true);
  });

  it('runs as a plain core and forgets a desktop app that is gone', () => {
    writeDesktopFile({ app: join(tmpdir(), 'no-such-dir', 'Alweice Hub.exe') });
    expect(route(npm)).toBe('core');
    expect(existsSync(desktopFilePath())).toBe(false);
    expect(vi.mocked(console.error).mock.calls.flat().join('\n')).toContain('is gone; using this npm copy');
  });

  it('runs as a plain core with a broken desktop.json and leaves it there', () => {
    writeFileSync(desktopFilePath(), '{ not json');
    expect(route(npm)).toBe('core');
    expect(readFileSync(desktopFilePath(), 'utf8')).toBe('{ not json');
  });

  it('runs as a plain core without desktop.json', () => {
    expect(route(npm)).toBe('core');
  });
});

describe('the npm copy next to the desktop app', () => {
  it('does nothing for any command and names both ways out', async () => {
    // Its own login item name, so another test file's login item can't be mistaken for one this registered
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test-refuse');
    writeDesktopFile({ app });
    const port = String(await freePort());
    const manager = serviceManager();
    for (const argv of [['status', '--port', port], ['start', '--port', port], ['stop', '--port', port], ['autostart', 'on', '--port', port], ['version'], ['--help'], []]) {
      vi.mocked(console.error).mockClear();
      const out = vi.spyOn(console, 'log').mockImplementation(() => {});
      expect(await main(argv, npm), argv.join(' ')).toBe(1);
      const err = vi.mocked(console.error).mock.calls.flat().join('\n');
      expect(err).toContain('npm uninstall -g @alweice0537/alweice-hub');
      expect(err).toContain('uninstall the desktop app first');
      expect(out).not.toHaveBeenCalled();
    }
    expect(await probe(Number(port))).toEqual({ state: 'stopped' });
    if (await manager.available()) expect(await manager.registered()).toBeNull();
  }, 30000);
});
