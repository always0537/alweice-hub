import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { readUpdateFile, updateFilePath, writeUpdateFile } from './update-file.ts';

afterEach(() => rmSync(updateFilePath(), { force: true }));

describe('update.json', () => {
  it('lives in the data folder the tests point at', () => {
    expect(dirname(updateFilePath())).toBe(process.env.HUB_DATA_DIR);
  });

  it('reads as {} when missing or not JSON', () => {
    expect(readUpdateFile()).toEqual({});
    writeFileSync(updateFilePath(), '{not json');
    expect(readUpdateFile()).toEqual({});
    writeFileSync(updateFilePath(), '[1, 2]');
    expect(readUpdateFile()).toEqual({});
    writeFileSync(updateFilePath(), 'null');
    expect(readUpdateFile()).toEqual({});
  });

  it('drops fields of the wrong type', () => {
    writeFileSync(
      updateFilePath(),
      JSON.stringify({
        attemptedAt: 5,
        checkedAt: null,
        latest: '0.3.0',
        notified: {},
        pending: { version: '0.3.0', download: 1, startedAt: 'x' },
        failed: { log: '/tmp/x.log' },
        other: 'kept out',
      }),
    );
    expect(readUpdateFile()).toEqual({ checkedAt: null, latest: '0.3.0', failed: { log: '/tmp/x.log' } });
  });

  it('merges a patch into the current file and reads back the same', () => {
    const first = writeUpdateFile({ attemptedAt: '2026-12-06T08:00:00.000Z', checkedAt: '2026-12-06T08:00:00.000Z', latest: '0.3.0' });
    expect(readUpdateFile()).toEqual(first);
    const pending = { version: '0.3.0', download: '/tmp/alweice-hub-update-Ab12Cd', startedAt: '2026-12-06T08:10:00.000Z' };
    const second = writeUpdateFile({ attemptedAt: '2026-12-06T09:00:00.000Z', pending, failed: null });
    expect(second).toEqual({ attemptedAt: '2026-12-06T09:00:00.000Z', checkedAt: '2026-12-06T08:00:00.000Z', latest: '0.3.0', pending, failed: null });
    expect(readUpdateFile()).toEqual(second);
  });

  it('replaces a file that is not JSON with the patch', () => {
    writeFileSync(updateFilePath(), '{broken');
    expect(writeUpdateFile({ latest: '0.3.0' })).toEqual({ latest: '0.3.0' });
    expect(readUpdateFile()).toEqual({ latest: '0.3.0' });
  });

  it('throws when the file can not be replaced, and removes its temporary file', () => {
    // A folder in the way makes the rename fail on every platform
    mkdirSync(updateFilePath());
    try {
      expect(() => writeUpdateFile({ latest: '0.3.0' })).toThrow();
      expect(readdirSync(dirname(updateFilePath())).filter((f) => f.endsWith('.tmp'))).toEqual([]);
    } finally {
      rmSync(updateFilePath(), { recursive: true, force: true });
    }
  });

  it('leaves no temporary file behind', () => {
    writeUpdateFile({ latest: '0.3.0' });
    expect(existsSync(updateFilePath())).toBe(true);
    expect(readdirSync(dirname(updateFilePath())).filter((f) => f.endsWith('.tmp'))).toEqual([]);
  });
});
