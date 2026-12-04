import { describe, expect, it } from 'vitest';
import { BACKGROUND_FLAG as CORE_FLAG } from '../../../core/src/launch.ts';
import type { EnsureResult } from '../core-api.ts';
import { BACKGROUND_FLAG, logLine, startInBackground } from './background.ts';

const core = (result: EnsureResult | Error) => ({
  calls: [] as unknown[],
  async ensure(options: unknown) {
    this.calls.push(options);
    if (result instanceof Error) throw result;
    return result;
  },
});

describe('startInBackground', () => {
  it('uses the flag the core registers', () => {
    expect(BACKGROUND_FLAG).toBe(CORE_FLAG);
  });

  it('starts the core like alweice-hub start and exits with 0', async () => {
    const c = core({ ok: true, action: 'start-self', message: 'Running' });
    const lines: string[] = [];
    expect(await startInBackground(c, 7801, true, (l) => lines.push(l))).toBe(0);
    expect(c.calls).toEqual([{ port: 7801, mode: 'start' }]);
    expect(lines).toEqual([]);
  });

  it('writes a failure to the log and exits with 1', async () => {
    const lines: string[] = [];
    const failed = core({ ok: false, reason: 'start-failed', message: 'The core did not start on port 7801.', log: '/l' });
    expect(await startInBackground(failed, 7801, true, (l) => lines.push(l))).toBe(1);
    expect(await startInBackground(core(new Error('boom')), 7801, true, (l) => lines.push(l))).toBe(1);
    expect(lines).toEqual(['--background: The core did not start on port 7801.', '--background: boom']);
  });

  it('does not start anything when this copy is not installed', async () => {
    const c = core({ ok: true, action: 'start-registered', message: 'Running' });
    const lines: string[] = [];
    expect(await startInBackground(c, 7801, false, (l) => lines.push(l))).toBe(1);
    expect(c.calls).toEqual([]);
    expect(lines[0]).toContain('not installed');
  });

  it('formats a log line', () => {
    expect(logLine('x', new Date('2026-12-04T00:00:00Z'))).toBe('2026-12-04T00:00:00.000Z x\n');
  });
});
