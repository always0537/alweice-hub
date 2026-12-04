import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import {
  checkVersions,
  expectedAssets,
  missingAssets,
  npmDecision,
  parseTag,
  sha256sums,
  writeSums,
} from './release-check.ts';

const SHA256_ABC = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad';
const SHA256_EMPTY = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';

describe('parseTag', () => {
  it('accepts v<major>.<minor>.<patch>', () => {
    expect(parseTag('v0.1.0')).toEqual({ version: '0.1.0' });
    expect(parseTag('v10.20.30')).toEqual({ version: '10.20.30' });
  });

  it.each(['v01.2.3', 'v1.0.0-beta.1', '0.1.0', 'v1.0'])('rejects %s', (tag) => {
    expect(parseTag(tag)).toHaveProperty('error', expect.stringContaining(tag));
  });
});

describe('checkVersions', () => {
  it('returns nothing when both match', () => {
    expect(checkVersions('1.2.3', '1.2.3', '1.2.3')).toEqual([]);
  });

  it('names core when it differs', () => {
    const errors = checkVersions('1.2.3', '1.2.0', '1.2.3');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('core/package.json has version 1.2.0');
  });

  it('names desktop when it differs', () => {
    const errors = checkVersions('1.2.3', '1.2.3', '0.9.0');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('desktop/package.json has version 0.9.0');
  });
});

describe('npmDecision', () => {
  it('publishes a version npm does not have', () => {
    expect(npmDecision(null, 'abc')).toBe('publish');
  });

  it('skips the same content', () => {
    expect(npmDecision('abc', 'abc')).toBe('skip');
  });

  it('fails on different content', () => {
    expect(npmDecision('abc', 'def')).toBe('fail');
  });
});

describe('expectedAssets', () => {
  it('lists the five installers', () => {
    expect(expectedAssets('1.2.3')).toEqual([
      'alweice-hub-1.2.3-win-x64.exe',
      'alweice-hub-1.2.3-mac-arm64.dmg',
      'alweice-hub-1.2.3-mac-x64.dmg',
      'alweice-hub-1.2.3-linux-x64.tar.gz',
      'alweice-hub-1.2.3-linux-arm64.tar.gz',
    ]);
  });
});

describe('missingAssets', () => {
  it('returns the expected ones not uploaded yet', () => {
    const expected = expectedAssets('1.2.3');
    const existing = [expected[0]!, expected[2]!, expected[4]!, 'SHA256SUMS'];
    expect(missingAssets(expected, existing)).toEqual([expected[1], expected[3]]);
  });
});

describe('sha256sums', () => {
  let dir: string;
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  it('writes sorted sha256sum lines', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    writeFileSync(join(dir, 'b'), 'abc');
    writeFileSync(join(dir, 'a'), '');
    const text = sha256sums([
      { name: 'b', path: join(dir, 'b') },
      { name: 'a', path: join(dir, 'a') },
    ]);
    expect(text).toBe(`${SHA256_EMPTY}  a\n${SHA256_ABC}  b\n`);
  });

  it('covers only the five installers of the version', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const names = expectedAssets('1.2.3');
    names.forEach((name, i) => writeFileSync(join(dir, name), i % 2 === 0 ? 'abc' : ''));
    writeFileSync(join(dir, 'SHA256SUMS'), `${SHA256_ABC}  stale\n`);
    writeFileSync(join(dir, 'notes.txt'), 'unrelated');
    writeFileSync(join(dir, 'alweice-hub-1.2.2-win-x64.exe'), 'older');

    const result = writeSums('1.2.3', dir);

    const lines = [...names].sort().map((name) => {
      const hash = names.indexOf(name) % 2 === 0 ? SHA256_ABC : SHA256_EMPTY;
      return `${hash}  ${name}\n`;
    });
    expect(result).toEqual({ text: lines.join('') });
    expect(readFileSync(join(dir, 'SHA256SUMS'), 'utf8')).toBe(lines.join(''));
  });

  it('reports missing installers and writes nothing', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const names = expectedAssets('1.2.3');
    writeFileSync(join(dir, names[0]!), 'abc');
    expect(writeSums('1.2.3', dir)).toEqual({ missing: names.slice(1) });
    expect(() => readFileSync(join(dir, 'SHA256SUMS'))).toThrow();
  });
});
