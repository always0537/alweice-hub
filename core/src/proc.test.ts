import { spawn } from 'node:child_process';
import { describe, expect, it } from 'vitest';
import { processStartedAt } from './core-file.ts';
import { alive, kill, parsePidTimes, parsePsLstart, startTimes, statStartTicks, verify } from './proc.ts';

const win = process.platform === 'win32';

async function exitedPid(): Promise<number> {
  const child = spawn(process.execPath, ['-e', '']);
  await new Promise((r) => child.once('exit', r));
  return child.pid!;
}

describe('alive', () => {
  it('is true for this process and false for one that has exited', async () => {
    expect(alive(process.pid)).toBe(true);
    expect(alive(await exitedPid())).toBe(false);
    expect(alive(0)).toBe(false);
    expect(alive(1.5)).toBe(false);
  });
});

describe('startTimes and verify', () => {
  it('finds this process started when it recorded', async () => {
    const t = (await startTimes([process.pid])).get(process.pid);
    expect(t).toBeInstanceOf(Date);
    expect(Math.abs(t!.getTime() - Date.parse(processStartedAt()))).toBeLessThan(10000);
  }, 15000);

  it('verifies only a live process with a matching start time', async () => {
    expect(await verify(process.pid, processStartedAt())).toBe(true);
    expect(await verify(process.pid, new Date(Date.parse(processStartedAt()) - 3600_000).toISOString())).toBe(false);
    expect(await verify(await exitedPid(), processStartedAt())).toBe(false);
  }, 20000);

  it.runIf(win)('looks up two pids in one query', async () => {
    const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)']);
    try {
      const times = await startTimes([process.pid, child.pid!]);
      expect(times.get(process.pid)).toBeInstanceOf(Date);
      expect(times.get(child.pid!)).toBeInstanceOf(Date);
    } finally {
      kill(child.pid!);
    }
  }, 15000);

  it('gives null for a pid that is gone', async () => {
    const pid = await exitedPid();
    expect((await startTimes([pid])).get(pid)).toBeNull();
  }, 15000);
});

describe('kill', () => {
  it('ends the process and does not throw for one that is gone', async () => {
    const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)']);
    const exited = new Promise((r) => child.once('exit', r));
    kill(child.pid!);
    await exited;
    expect(alive(child.pid!)).toBe(false);
    expect(() => kill(child.pid!)).not.toThrow();
  });
});

describe('parsers', () => {
  it('reads ps lstart lines in local time', () => {
    const m = parsePsLstart('  123 Thu Dec  4 16:00:05 2026\n45678 Mon Jan 12 01:02:03 2027\nbad line\n');
    expect(m.get(123)).toEqual(new Date(2026, 11, 4, 16, 0, 5));
    expect(m.get(45678)).toEqual(new Date(2027, 0, 12, 1, 2, 3));
    expect(m.size).toBe(2);
  });

  it('reads PowerShell pid and ISO lines', () => {
    const m = parsePidTimes('12\t2026-12-04T08:00:00.1234567Z\r\n34\tnot-a-date\r\n');
    expect(m.get(12)?.toISOString()).toBe('2026-12-04T08:00:00.123Z');
    expect(m.has(34)).toBe(false);
  });

  it('counts /proc stat fields after the last parenthesis', () => {
    const fields = Array.from({ length: 50 }, (_, i) => String(i + 3));
    expect(statStartTicks(`99 (a b) c)) ${fields.join(' ')}`)).toBe(22);
  });
});
