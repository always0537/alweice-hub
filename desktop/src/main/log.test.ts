import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { appendLog, fallbackLogFile, logLine } from './log.ts';

const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
  vi.restoreAllMocks();
});

describe('logLine', () => {
  it('puts the time in front', () => {
    expect(logLine('x', new Date('2026-12-04T00:00:00Z'))).toBe('2026-12-04T00:00:00.000Z x\n');
  });
});

describe('fallbackLogFile', () => {
  it("is the core's log: under HUB_DATA_DIR, else ~/.alweice-hub", () => {
    expect(fallbackLogFile({ HUB_DATA_DIR: join('/tmp', 'd') }, '/home/me')).toBe(join('/tmp', 'd', 'logs', 'hub.log'));
    expect(fallbackLogFile({}, join('/home', 'me'))).toBe(join('/home', 'me', '.alweice-hub', 'logs', 'hub.log'));
  });
});

describe('appendLog', () => {
  it('creates the folder and writes each line with its own time, skipping empty ones', () => {
    const dir = mkdtempSync(join(tmpdir(), 'alweice-hub-log-'));
    dirs.push(dir);
    const file = join(dir, 'logs', 'hub.log');
    appendLog(file, 'one\r\n\ntwo\n');
    appendLog(file, 'three');
    const lines = readFileSync(file, 'utf8').split('\n');
    expect(lines.map((l) => l.slice(l.indexOf(' ') + 1))).toEqual(['one', 'two', 'three', '']);
    for (const l of lines.slice(0, 3)) expect(Number.isNaN(Date.parse(l.slice(0, l.indexOf(' '))))).toBe(false);
  });

  it('never throws', () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    const dir = mkdtempSync(join(tmpdir(), 'alweice-hub-log-'));
    dirs.push(dir);
    // A folder where the file should be
    expect(() => appendLog(dir, 'x')).not.toThrow();
    expect(err).toHaveBeenCalled();
  });
});
