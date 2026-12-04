import { existsSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { desktopFilePath, readDesktopFile, removeDesktopFile, writeDesktopFile } from './desktop-file.ts';

const app = join(mkdtempSync(join(tmpdir(), 'alweice-hub-app-')), 'Alweice Hub.exe');

afterEach(() => removeDesktopFile());

describe('desktop.json', () => {
  it('writes, merges and reads back', () => {
    expect(writeDesktopFile({ app, pid: 10, startedAt: '2026-12-04T08:00:00.000Z' })).toEqual({
      app,
      pid: 10,
      startedAt: '2026-12-04T08:00:00.000Z',
      port: null,
      windowOpen: false,
    });
    writeDesktopFile({ port: 7801 });
    expect(readDesktopFile()).toEqual({ app, pid: 10, startedAt: '2026-12-04T08:00:00.000Z', port: 7801, windowOpen: false });
    writeDesktopFile({ pid: null, port: null, windowOpen: true });
    expect(readDesktopFile()).toEqual({ app, pid: null, startedAt: '2026-12-04T08:00:00.000Z', port: null, windowOpen: true });
  });

  it('needs the app path for the first write', () => {
    expect(() => writeDesktopFile({ pid: 1 })).toThrow('app path');
    expect(existsSync(desktopFilePath())).toBe(false);
  });

  it('reads a broken or unknown file as none', () => {
    for (const text of ['{', '[]', '{"app":1}', '{"app":"x","pid":"1","startedAt":null,"port":null,"windowOpen":false}', '{"app":"x","pid":null,"startedAt":null,"port":null}']) {
      writeFileSync(desktopFilePath(), text);
      expect(readDesktopFile(), text).toBeNull();
    }
  });
});
