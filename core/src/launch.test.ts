import { describe, expect, it } from 'vitest';
import { BACKGROUND_FLAG, BIN, sameLaunch, selfLaunch } from './launch.ts';
import { spawnEnv } from './spawn-env.ts';

describe('selfLaunch', () => {
  it('runs this package with this Node', () => {
    expect(selfLaunch({ PATH: '/bin' })).toEqual({ argv: [process.execPath, BIN], env: {}, path: '/bin' });
    expect(BIN.replace(/\\/g, '/')).toMatch(/\/core\/bin\/alweice-hub\.js$/);
  });

  it('uses the desktop launcher when set and passes the data folder on', () => {
    expect(selfLaunch({ ALWEICE_HUB_LAUNCHER: '/opt/Alweice Hub/alweice-hub', HUB_DATA_DIR: '/tmp/x' })).toEqual({
      argv: ['/opt/Alweice Hub/alweice-hub'],
      env: { HUB_DATA_DIR: '/tmp/x' },
      path: '',
    });
  });
});

describe('selfLaunch on Windows', () => {
  const env = { ALWEICE_HUB_LAUNCHER: 'C:\\Hub\\bin\\alweice-hub.cmd' };

  it('registers the desktop app itself with its background flag', () => {
    const rt = { platform: 'win32' as const, execPath: 'C:\\Hub\\Alweice Hub.exe', electron: true };
    expect(selfLaunch(env, rt).argv).toEqual(['C:\\Hub\\Alweice Hub.exe', BACKGROUND_FLAG]);
  });

  it('keeps the npm package on node and its bin', () => {
    const rt = { platform: 'win32' as const, execPath: 'C:\\node\\node.exe', electron: false };
    expect(selfLaunch({}, rt).argv).toEqual(['C:\\node\\node.exe', BIN]);
  });

  it('keeps the launcher on macOS and Linux', () => {
    const rt = { platform: 'linux' as const, execPath: '/opt/hub/alweice-hub-desktop', electron: true };
    expect(selfLaunch({ ALWEICE_HUB_LAUNCHER: '/opt/hub/bin/alweice-hub' }, rt).argv).toEqual(['/opt/hub/bin/alweice-hub']);
  });
});

describe('sameLaunch', () => {
  it('compares argv, ignoring case only on Windows', () => {
    expect(sameLaunch(['C:\\Node\\node.exe', 'C:\\x.js'], ['c:\\node\\NODE.exe', 'C:\\x.js'], 'win32')).toBe(true);
    expect(sameLaunch(['/a/node', '/x.js'], ['/A/node', '/x.js'], 'linux')).toBe(false);
    expect(sameLaunch(['/a/node', '/x.js'], ['/a/node', '/x.js'], 'darwin')).toBe(true);
    expect(sameLaunch(['/a/node'], ['/a/node', '/x.js'], 'linux')).toBe(false);
    expect(sameLaunch(null, ['/a/node'], 'linux')).toBe(false);
  });
});

describe('spawnEnv', () => {
  it('drops the Electron and launcher variables and keeps the rest', () => {
    const base = { PATH: '/bin', ELECTRON_RUN_AS_NODE: '1', ALWEICE_HUB_LAUNCHER: '/x', HUB_DATA_DIR: '/d' };
    expect(spawnEnv(base)).toEqual({ PATH: '/bin', HUB_DATA_DIR: '/d' });
    expect(base.ELECTRON_RUN_AS_NODE).toBe('1');
  });
});
