import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { findOnPath, loginItemAlive, npmCopyPresent, pathFromShell } from './npm-copy.ts';
import { plist } from './service/launchd.ts';

const win = process.platform === 'win32';
const temp = (name: string) => mkdtempSync(join(tmpdir(), `alweice-hub-${name}-`));
const bin = win ? 'alweice-hub.cmd' : 'alweice-hub';

describe('findOnPath', () => {
  it('finds alweice-hub on one of the directories', async () => {
    const [empty, dir] = [temp('empty'), temp('bin')];
    writeFileSync(join(dir, bin), '');
    expect(await findOnPath([empty, dir], [])).toBe(join(dir, bin));
    expect(await findOnPath([`"${dir}"`], [])).toBe(join(dir, bin));
    expect(await findOnPath([`${dir}${win ? '\\' : '/'}`], [])).toBe(join(dir, bin));
  });

  it('finds nothing on an empty PATH or without the command', async () => {
    expect(await findOnPath([], [])).toBeNull();
    expect(await findOnPath(['', temp('empty')], [])).toBeNull();
  });

  it('skips a directory under the excluded ones', async () => {
    const app = temp('app');
    writeFileSync(join(app, bin), '');
    expect(await findOnPath([app], [app])).toBeNull();
  });

  // On Windows a copy would stand in for the link, and its real path is outside the app, so it would be found
  it.skipIf(win)('skips a link that resolves into the app bundle', async () => {
    const [app, local] = [temp('app'), temp('local')];
    mkdirSync(join(app, 'Contents', 'Resources', 'bin'), { recursive: true });
    writeFileSync(join(app, 'Contents', 'Resources', 'bin', 'alweice-hub'), '');
    symlinkSync(join(app, 'Contents', 'Resources', 'bin', 'alweice-hub'), join(local, 'alweice-hub'));
    expect(await findOnPath([local], [app])).toBeNull();
    expect(await findOnPath([local], [])).toBe(join(local, 'alweice-hub'));
    const dangling = temp('dangling');
    symlinkSync(join(app, 'gone'), join(dangling, 'alweice-hub'));
    expect(await findOnPath([dangling], [])).toBeNull();
  });
});

describe('npm login item', () => {
  const launch = (script: string) => ({ argv: [process.execPath, script], env: {}, path: '/usr/bin' });

  it('counts while the package script (the second argument) exists, not while node does', () => {
    const dir = temp('npm');
    const script = join(dir, 'alweice-hub.js');
    writeFileSync(script, '');
    expect(loginItemAlive(plist(launch(script), 7800, '/l'))).toBe(true);
    expect(loginItemAlive(plist(launch(join(dir, 'gone.js')), 7800, '/l'))).toBe(false);
    expect(loginItemAlive(plist({ ...launch(script), argv: [join(dir, 'no-node'), script] }, 7800, '/l'))).toBe(true);
    expect(loginItemAlive('<plist></plist>')).toBe(false);
    // The shape the desktop app's launcher writes: the second argument is the command, not a path
    expect(loginItemAlive(plist({ ...launch(script), argv: ['/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub'] }, 7800, '/l'))).toBe(false);
  });
});

describe('pathFromShell', () => {
  it('takes the last line, after anything a login profile printed', () => {
    expect(pathFromShell('/opt/homebrew/bin:/usr/bin\n')).toEqual(['/opt/homebrew/bin', '/usr/bin']);
    expect(pathFromShell('Welcome\nnvm: using v24\n/Users/a/.nvm/bin:/usr/bin\n')).toEqual(['/Users/a/.nvm/bin', '/usr/bin']);
    expect(pathFromShell('')).toEqual([]);
  });
});

describe('npmCopyPresent', () => {
  it('is true when the PATH has another alweice-hub and false otherwise', async () => {
    const dir = temp('bin');
    expect(await npmCopyPresent({ pathDirs: [dir], exclude: [] }, 'linux')).toBe(false);
    writeFileSync(join(dir, 'alweice-hub'), '');
    expect(await npmCopyPresent({ pathDirs: [dir], exclude: [] }, 'linux')).toBe(true);
    expect(await npmCopyPresent({ pathDirs: [dir], exclude: [dir] }, 'linux')).toBe(false);
  });
});
