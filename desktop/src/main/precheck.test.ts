import { describe, expect, it } from 'vitest';
import { loginSetup, NOT_INSTALLED_LINUX, NOT_INSTALLED_MAC, NPM_INSTALLED_MAC, precheck, type LoginSetupInput, type PrecheckInput } from './precheck.ts';

function input(over: Partial<PrecheckInput>, npm = false) {
  let calls = 0;
  const i: PrecheckInput = {
    platform: 'darwin',
    isPackaged: true,
    appPath: '/Applications/Alweice Hub.app',
    home: '/Users/me',
    launcherExists: true,
    desktopJsonExists: false,
    npmInstalled: async () => {
      calls++;
      return npm;
    },
    ...over,
  };
  return { i, calls: () => calls };
}

describe('precheck', () => {
  it('never stops an unpackaged app', async () => {
    for (const platform of ['win32', 'darwin', 'linux'] as const) {
      const f = input({ platform, isPackaged: false, appPath: '/tmp/x.app', launcherExists: false }, true);
      expect(await precheck(f.i)).toBeNull();
      expect(f.calls()).toBe(0);
    }
  });

  it('never stops the Windows app and leaves the npm check to Setup', async () => {
    const f = input({ platform: 'win32', launcherExists: false }, true);
    expect(await precheck(f.i)).toBeNull();
    expect(f.calls()).toBe(0);
  });

  it('macOS: lets an app in /Applications or ~/Applications run', async () => {
    expect(await precheck(input({ appPath: '/Applications/Alweice Hub.app' }).i)).toBeNull();
    expect(await precheck(input({ appPath: '/Users/me/Applications/Alweice Hub.app' }).i)).toBeNull();
  });

  it('macOS: stops an app opened from the dmg, Downloads or a translocated folder', async () => {
    for (const appPath of [
      '/Volumes/Alweice Hub/Alweice Hub.app',
      '/Users/me/Downloads/Alweice Hub.app',
      '/private/var/folders/xy/abc/T/AppTranslocation/1234-5678/d/Alweice Hub.app',
      '/Applications/Tools/Alweice Hub.app',
    ]) {
      const f = input({ appPath }, true);
      expect(await precheck(f.i)).toEqual({ message: NOT_INSTALLED_MAC });
      expect(f.calls()).toBe(0);
    }
  });

  it('macOS: checks for the npm version only on the first open', async () => {
    const first = input({ desktopJsonExists: false }, true);
    expect(await precheck(first.i)).toEqual({ message: NPM_INSTALLED_MAC });
    expect(first.calls()).toBe(1);

    const later = input({ desktopJsonExists: true }, true);
    expect(await precheck(later.i)).toBeNull();
    expect(later.calls()).toBe(0);

    const none = input({ desktopJsonExists: false }, false);
    expect(await precheck(none.i)).toBeNull();
    expect(none.calls()).toBe(1);
  });

  it('Linux: stops a copy whose launcher install.sh never wrote, and leaves the npm check to install.sh', async () => {
    const missing = input({ platform: 'linux', launcherExists: false }, true);
    expect(await precheck(missing.i)).toEqual({ message: NOT_INSTALLED_LINUX });
    const installed = input({ platform: 'linux', launcherExists: true }, true);
    expect(await precheck(installed.i)).toBeNull();
    expect(missing.calls() + installed.calls()).toBe(0);
  });

  it('gives both ways out and all three commands when the npm version is there', () => {
    for (const s of ['`alweice-hub stop`', '`alweice-hub autostart off`', '`npm uninstall -g @alweice0537/alweice-hub`', 'open Alweice Hub again', 'move Alweice Hub to the Trash']) {
      expect(NPM_INSTALLED_MAC).toContain(s);
    }
  });
});

function setup(over: Partial<LoginSetupInput>) {
  const calls: unknown[][] = [];
  const i: LoginSetupInput = {
    platform: 'darwin',
    isPackaged: true,
    appPath: '/Applications/Alweice Hub.app',
    port: null,
    launcher: '/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub',
    home: '/Users/me',
    register: async (...a: unknown[]) => {
      calls.push(['register', ...a]);
    },
    addToPath: async (...a: unknown[]) => {
      calls.push(['addToPath', ...a]);
    },
    log: (t) => calls.push(['log', t]),
    ...over,
  };
  return { i, calls };
}

describe('loginSetup', () => {
  it('packaged macOS: writes the login item with the .app, and puts the command on PATH', async () => {
    const f = setup({});
    await loginSetup(f.i);
    expect(f.calls).toEqual([
      ['register', '/Applications/Alweice Hub.app'],
      ['addToPath', '/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub', '/Users/me'],
    ]);
  });

  it('passes --port on', async () => {
    const f = setup({ port: 7801 });
    await loginSetup(f.i);
    expect(f.calls[0]).toEqual(['register', '/Applications/Alweice Hub.app', 7801]);
  });

  it('never registers unpackaged, on Windows or on Linux', async () => {
    for (const over of [{ isPackaged: false }, { platform: 'win32' as const }, { platform: 'linux' as const }]) {
      const f = setup(over);
      await loginSetup(f.i);
      expect(f.calls).toEqual([]);
    }
  });

  it('logs a failure and carries on', async () => {
    const f = setup({
      register: async () => {
        throw new Error('read-only');
      },
    });
    await loginSetup(f.i);
    expect(f.calls.map((c) => c[0])).toEqual(['log', 'addToPath']);
  });
});
