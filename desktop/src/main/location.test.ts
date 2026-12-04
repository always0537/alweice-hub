import { describe, expect, it } from 'vitest';
import { appBundlePath, inApplications, launcherPath, portArg } from './location.ts';

describe('inApplications', () => {
  const home = '/Users/me';

  it('accepts an app directly in /Applications or ~/Applications', () => {
    expect(inApplications('/Applications/Alweice Hub.app', home)).toBe(true);
    expect(inApplications('/Users/me/Applications/Alweice Hub.app', home)).toBe(true);
  });

  it('refuses anywhere else', () => {
    expect(inApplications('/Applications/Sub/Alweice Hub.app', home)).toBe(false);
    expect(inApplications('/private/var/folders/x1/abc/T/AppTranslocation/1234-ABCD/d/Alweice Hub.app', home)).toBe(false);
    expect(inApplications('/Users/me/Downloads/Alweice Hub.app', home)).toBe(false);
    expect(inApplications('/Volumes/Alweice Hub/Alweice Hub.app', home)).toBe(false);
  });
});

describe('appBundlePath', () => {
  it('goes up from the executable to the .app', () => {
    expect(appBundlePath('/Applications/Alweice Hub.app/Contents/MacOS/Alweice Hub')).toBe('/Applications/Alweice Hub.app');
  });
});

describe('launcherPath', () => {
  it('per platform', () => {
    expect(launcherPath('win32', 'C:\\Apps\\Hub\\Alweice Hub.exe', 'C:\\Apps\\Hub\\resources')).toBe('C:\\Apps\\Hub\\bin\\alweice-hub.cmd');
    expect(launcherPath('darwin', '/Applications/Alweice Hub.app/Contents/MacOS/Alweice Hub', '/Applications/Alweice Hub.app/Contents/Resources')).toBe(
      '/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub',
    );
    expect(launcherPath('linux', '/home/me/.local/share/alweice-hub/desktop/alweice-hub-desktop', '/x')).toBe(
      '/home/me/.local/share/alweice-hub/desktop/bin/alweice-hub',
    );
  });
});

describe('portArg', () => {
  it('reads --port or defaults to 7800', () => {
    expect(portArg(['electron', '.'])).toBe(7800);
    expect(portArg(['Alweice Hub.exe', '--port', '7801'])).toBe(7801);
    expect(() => portArg(['x', '--port', 'abc'])).toThrow(/--port/);
    expect(() => portArg(['x', '--port', '1e3'])).toThrow(/--port/);
    expect(() => portArg(['x', '--port'])).toThrow(/--port/);
  });
});
