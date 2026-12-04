import { createServer } from 'node:net';
import { describe, expect, it } from 'vitest';
import type { Probe, StopResult } from '../core-api.ts';
import { portStep } from './port-policy.ts';
import { choosePort, freePort } from './port.ts';

describe('portStep', () => {
  it('always uses a --port', () => {
    expect(portStep({ fixed: true })).toBe('fixed');
    expect(portStep({ fixed: true, probe: 'foreign', stop: { foreign: true } })).toBe('fixed');
  });

  it('probes the default port first', () => {
    expect(portStep({ fixed: false })).toBe('probe');
  });

  it('uses the default port when nothing is on it', () => {
    expect(portStep({ fixed: false, probe: 'stopped' })).toBe('default');
  });

  it('stops whatever is on the default port before anything else', () => {
    expect(portStep({ fixed: false, probe: 'running' })).toBe('stop');
    expect(portStep({ fixed: false, probe: 'foreign' })).toBe('stop');
  });

  it("keeps the default port once this user's core on it is stopped", () => {
    expect(portStep({ fixed: false, probe: 'running', stop: { foreign: false } })).toBe('default');
    expect(portStep({ fixed: false, probe: 'foreign', stop: { foreign: false } })).toBe('default');
  });

  it('moves to a free port only when another program holds the default one', () => {
    expect(portStep({ fixed: false, probe: 'foreign', stop: { foreign: true } })).toBe('free');
  });
});

function deps(probe: Probe['state'], stop: StopResult) {
  const calls: string[] = [];
  return {
    calls,
    d: {
      probe: async (p: number): Promise<Probe> => {
        calls.push(`probe ${p}`);
        return probe === 'running' ? { state: 'running', version: '0.1.0', api: 1, pid: 1 } : { state: probe };
      },
      stopCore: async (p: number) => {
        calls.push(`stopCore ${p}`);
        return stop;
      },
      freePort: async () => 50123,
      log: () => {},
    },
  };
}

describe('choosePort', () => {
  it('does not touch the default port when --port is given', async () => {
    const f = deps('foreign', { ok: true, foreign: true, message: '' });
    expect(await choosePort(7805, 7801, f.d)).toBe(7805);
    expect(f.calls).toEqual([]);
  });

  it('takes the default port over from a core of its own', async () => {
    const f = deps('running', { ok: true, foreign: false, message: 'Stopped.' });
    expect(await choosePort(null, 7801, f.d)).toBe(7801);
    expect(f.calls).toEqual(['probe 7801', 'stopCore 7801']);
  });

  it('moves to a free port when another program holds the default one', async () => {
    const f = deps('foreign', { ok: true, foreign: true, message: '' });
    expect(await choosePort(null, 7801, f.d)).toBe(50123);
  });

  it('uses the default port when it is free', async () => {
    const f = deps('stopped', { ok: true, foreign: false, message: '' });
    expect(await choosePort(null, 7801, f.d)).toBe(7801);
    expect(f.calls).toEqual(['probe 7801']);
  });
});

describe('freePort', () => {
  it('returns a port that can be listened on', async () => {
    const port = await freePort();
    expect(port).toBeGreaterThan(0);
    const s = createServer();
    await new Promise<void>((resolve, reject) => {
      s.once('error', reject);
      s.listen(port, '127.0.0.1', () => resolve());
    });
    await new Promise((r) => s.close(r));
  });
});
