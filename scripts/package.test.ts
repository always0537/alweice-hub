import { createHash } from 'node:crypto';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { checksums } from './package.ts';

describe('checksums', () => {
  it("lists this version's packages in sha256sum's format", () => {
    const dir = mkdtempSync(join(tmpdir(), 'sums-'));
    writeFileSync(join(dir, 'alweice-hub-1.2.0-win-x64.zip'), 'w');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-linux-x64.tar.gz'), 'l');
    writeFileSync(join(dir, 'alweice-hub-1.1.0-linux-x64.tar.gz'), 'old');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-rc.1-linux-x64.tar.gz'), 'rc');
    writeFileSync(join(dir, 'alweice-hub-1.2.0-linux-x64.zip'), 'wrong extension');
    const sha = (s: string) => createHash('sha256').update(s).digest('hex');
    expect(checksums(dir, '1.2.0')).toBe(`${sha('l')}  alweice-hub-1.2.0-linux-x64.tar.gz\n${sha('w')}  alweice-hub-1.2.0-win-x64.zip\n`);
  });
});
