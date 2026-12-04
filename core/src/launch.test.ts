import { describe, expect, it } from 'vitest';
import { BIN, sameLaunch, selfLaunch } from './launch.ts';
import { spawnEnv } from './spawn-env.ts';

describe('selfLaunch', () => {
  it('runs this package with this Node', () => {
    expect(selfLaunch({ PATH: '/bin' })).toEqual({ argv: [process.execPath, BIN], env: {}, path: '/bin' });
    expect(BIN.replace(/\\/g, '/')).toMatch(/\/core\/bin\/alweice-hub\.js$/);
  });

  it('passes the data folder on and ignores a desktop launcher in the environment', () => {
    expect(selfLaunch({ ALWEICE_HUB_LAUNCHER: '/opt/Alweice Hub/alweice-hub', HUB_DATA_DIR: '/tmp/x' })).toEqual({
      argv: [process.execPath, BIN],
      env: { HUB_DATA_DIR: '/tmp/x' },
      path: '',
    });
  });

  it('keeps the npm package on node and its bin on Windows', () => {
    const rt = { platform: 'win32' as const, execPath: 'C:\\node\\node.exe', electron: false };
    expect(selfLaunch({}, rt).argv).toEqual(['C:\\node\\node.exe', BIN]);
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
