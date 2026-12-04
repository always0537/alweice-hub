import { existsSync, writeFileSync } from 'node:fs';
import { afterEach, describe, expect, it } from 'vitest';
import { coreFilePath, processStartedAt, readCoreFile, removeCoreFileIfMine, writeCoreFile } from './core-file.ts';

afterEach(() => removeCoreFileIfMine(readCoreFile()?.pid ?? -1));

describe('core.json', () => {
  it('reads back what was written', () => {
    const data = { pid: 1234, port: 7801, startedAt: '2026-12-04T08:00:00.000Z' };
    expect(writeCoreFile(data)).toBe(true);
    expect(readCoreFile()).toEqual(data);
  });

  it('reads a broken file, a missing field or a wrong type as none', () => {
    for (const text of ['{', '[]', 'null', '{"pid":1,"port":7800}', '{"pid":"1","port":7800,"startedAt":"2026-12-04T08:00:00.000Z"}', '{"pid":1,"port":7800,"startedAt":"yesterday"}']) {
      writeFileSync(coreFilePath(), text);
      expect(readCoreFile(), text).toBeNull();
    }
  });

  it('is removed only by the process it names', () => {
    writeCoreFile({ pid: 1234, port: 7801, startedAt: processStartedAt() });
    removeCoreFileIfMine(4321);
    expect(existsSync(coreFilePath())).toBe(true);
    removeCoreFileIfMine(1234);
    expect(existsSync(coreFilePath())).toBe(false);
  });

  it('records when this process started, not when the file is written', async () => {
    const first = Date.parse(processStartedAt());
    expect(Math.abs(first - (Date.now() - process.uptime() * 1000))).toBeLessThan(1000);
    await new Promise((r) => setTimeout(r, 300));
    expect(Math.abs(Date.parse(processStartedAt()) - first)).toBeLessThan(100);
  });
});
