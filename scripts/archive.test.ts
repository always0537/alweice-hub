import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';
import { describe, expect, it } from 'vitest';
import { tarGz, type Entry } from './archive.ts';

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
