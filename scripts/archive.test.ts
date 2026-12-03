import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync, inflateRawSync } from 'node:zlib';
import { describe, expect, it } from 'vitest';
import { tarGz, zip, type Entry } from './archive.ts';

const longName = `pkg/${'deep/'.repeat(25)}file.txt`;
const entries: Entry[] = [
  { path: 'pkg', dir: true },
  { path: 'pkg/bin/run', data: Buffer.from('#!/bin/sh\necho hi\n'), mode: 0o755 },
  { path: longName, data: Buffer.from('long'), mode: 0o644 },
];

describe('tarGz', () => {
  it('keeps modes and long names, and system tar reads it', () => {
    const out = tarGz(entries);
    const raw = gunzipSync(out);
    expect(raw.subarray(512, 512 + 11).toString()).toBe('pkg/bin/run');
    expect(raw.subarray(512 + 100, 512 + 107).toString()).toBe('0000755');

    const dir = mkdtempSync(join(tmpdir(), 'tar-'));
    writeFileSync(join(dir, 'a.tar.gz'), out);
    execFileSync('tar', ['-xzf', 'a.tar.gz'], { cwd: dir });
    expect(readFileSync(join(dir, 'pkg/bin/run'), 'utf8')).toBe('#!/bin/sh\necho hi\n');
    expect(readFileSync(join(dir, longName), 'utf8')).toBe('long');
  });
});

describe('zip', () => {
  it('writes deflated entries with a central directory', () => {
    const out = zip(entries);
    expect(out.readUInt32LE(0)).toBe(0x04034b50);
    const end = out.subarray(out.length - 22);
    expect(end.readUInt32LE(0)).toBe(0x06054b50);
    expect(end.readUInt16LE(10)).toBe(3);

    // The second entry: skip the directory's header and name
    let at = 30 + 'pkg/'.length;
    const nameLen = out.readUInt16LE(at + 26);
    const size = out.readUInt32LE(at + 18);
    expect(out.subarray(at + 30, at + 30 + nameLen).toString()).toBe('pkg/bin/run');
    at += 30 + nameLen;
    expect(inflateRawSync(out.subarray(at, at + size)).toString()).toBe('#!/bin/sh\necho hi\n');
  });
});
