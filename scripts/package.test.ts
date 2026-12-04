import { createHash } from 'node:crypto';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { checksums, desktopMode } from './package.ts';

describe('checksums', () => {
  it("lists this version's packages and desktop apps in sha256sum's format", () => {
    const dir = mkdtempSync(join(tmpdir(), 'sums-'));
    writeFileSync(join(dir, 'alweice-hub-1.2.0-win-x64.exe'), 'w');
    writeFileSync(join(dir, 'alweice-hub-desktop-1.2.0-linux-x64.tar.gz'), 'd');
    writeFileSync(join(dir, 'alweice-hub-desktop-1.1.0-linux-x64.tar.gz'), 'old desktop');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-win-x64.zip'), 'old windows format');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-linux-x64.tar.gz'), 'l');
    writeFileSync(join(dir, 'alweice-hub-1.1.0-linux-x64.tar.gz'), 'old');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-rc.1-linux-x64.tar.gz'), 'rc');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-linux-x64.zip'), 'wrong extension');
    const sha = (s: string) => createHash('sha256').update(s).digest('hex');
    expect(checksums(dir, '1.2.0')).toBe(
      `${sha('l')}  alweice-hub-1.2.0-linux-x64.tar.gz\n${sha('w')}  alweice-hub-1.2.0-win-x64.exe\n${sha('d')}  alweice-hub-desktop-1.2.0-linux-x64.tar.gz\n`,
    );
  });
});

describe('desktopMode', () => {
  it('makes the extensionless files at the top executable', () => {
    expect(desktopMode('alweice-agent-hub')).toBe(0o755);
    expect(desktopMode('chrome-sandbox')).toBe(0o755);
    expect(desktopMode('chrome_crashpad_handler')).toBe(0o755);
    expect(desktopMode('libffmpeg.so')).toBe(0o644);
    expect(desktopMode('resources/app/package.json')).toBe(0o644);
    expect(desktopMode('locales/en-US.pak')).toBe(0o644);
  });
});
