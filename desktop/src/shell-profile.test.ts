import { mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { addToPath, PATH_LINE, withPathLine } from './shell-profile.ts';

describe('withPathLine', () => {
  it('creates the file content when there is no file', () => {
    expect(withPathLine(null)).toBe(`${PATH_LINE}\n`);
  });

  it('adds the line to an empty file', () => {
    expect(withPathLine('')).toBe(`${PATH_LINE}\n`);
  });

  it('leaves a file that already has the line', () => {
    expect(withPathLine(`alias ll='ls -l'\n${PATH_LINE}\n`)).toBeNull();
    expect(withPathLine(`${PATH_LINE}\r\n`)).toBeNull();
  });

  it('appends after other PATH settings without changing them', () => {
    const other = 'export PATH="$HOME/.local/bin:$PATH"\nexport PATH="/opt/bin:$PATH"';
    expect(withPathLine(other)).toBe(`${other}\n${PATH_LINE}\n`);
    expect(withPathLine(`${other}\n`)).toBe(`${other}\n${PATH_LINE}\n`);
  });
});

// Symlinks need extra rights on Windows; the function only runs on macOS
describe.skipIf(process.platform === 'win32')('addToPath', () => {
  let home = '';
  afterEach(() => rmSync(home, { recursive: true, force: true }));

  it('links the launcher and adds the line to .zprofile and an existing .bash_profile', async () => {
    home = mkdtempSync(join(tmpdir(), 'alweice-hub-home-'));
    writeFileSync(join(home, '.bash_profile'), 'echo hi\n');
    await addToPath('/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub', home);
    await addToPath('/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub', home);
    expect(readlinkSync(join(home, '.local', 'bin', 'alweice-hub'))).toBe('/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub');
    expect(readFileSync(join(home, '.zprofile'), 'utf8')).toBe(`${PATH_LINE}\n`);
    expect(readFileSync(join(home, '.bash_profile'), 'utf8')).toBe(`echo hi\n${PATH_LINE}\n`);
  });

  it('keeps an existing ~/.local/bin/alweice-hub and leaves out a missing .bash_profile', async () => {
    home = mkdtempSync(join(tmpdir(), 'alweice-hub-home-'));
    mkdirSync(join(home, '.local', 'bin'), { recursive: true });
    symlinkSync('/somewhere/else', join(home, '.local', 'bin', 'alweice-hub'));
    await addToPath('/Applications/Alweice Hub.app/Contents/Resources/bin/alweice-hub', home);
    expect(readlinkSync(join(home, '.local', 'bin', 'alweice-hub'))).toBe('/somewhere/else');
    expect(() => readFileSync(join(home, '.bash_profile'))).toThrow();
  });
});
