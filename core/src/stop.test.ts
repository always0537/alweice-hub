import { afterEach, describe, expect, it, vi } from 'vitest';
import { CLI, freePort, Procs, until } from '../test/helpers.ts';
import { logFile } from './config.ts';
import { readCoreFile, type CoreFile } from './core-file.ts';
import { probe, type Probe } from './probe.ts';
import { alive } from './proc.ts';
import { stopCore, type StopDeps } from './stop.ts';

const PORT = 7801;
const running: Probe = { state: 'running', version: '0.1.0', api: 1, pid: 4242 };
const file: CoreFile = { pid: 4242, port: PORT, startedAt: '2026-12-04T08:00:00.000Z' };

/** probes answer in order; the last one repeats */
function fake(probes: Probe['state'][] | Probe[], opts: { file?: CoreFile | null; verified?: boolean } = {}) {
  const queue = probes.map((p) => (typeof p === 'string' ? (p === 'running' ? running : { state: p }) : p)) as Probe[];
  let clock = 0;
  const deps = {
    probe: vi.fn(async (_port: number, _ms: number) => (queue.length > 1 ? queue.shift()! : queue[0]!)),
    readCoreFile: vi.fn(() => (opts.file === undefined ? file : opts.file)),
    verify: vi.fn(async (_pid: number, _startedAt: string, _ms: number) => opts.verified ?? true),
    kill: vi.fn((_pid: number) => {}),
    askToStop: vi.fn(async (_port: number, _ms: number) => {}),
    sleep: vi.fn(async (ms: number) => {
      clock += ms;
    }),
    now: () => clock,
  } satisfies StopDeps;
  return deps;
}

describe('stopCore decisions', () => {
  it('does nothing when nothing listens', async () => {
    const d = fake(['stopped']);
    expect(await stopCore(PORT, d)).toEqual({ ok: true, foreign: false, message: 'Not running.' });
    expect(d.askToStop).not.toHaveBeenCalled();
    expect(d.readCoreFile).not.toHaveBeenCalled();
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('leaves another program alone when there is no core.json', async () => {
    const d = fake(['foreign'], { file: null });
    expect(await stopCore(PORT, d)).toEqual({ ok: true, foreign: true, message: `Not running. Port ${PORT} is used by another program.` });
    expect(d.verify).not.toHaveBeenCalled();
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('leaves another program alone when core.json is for another port', async () => {
    const d = fake(['foreign'], { file: { ...file, port: PORT + 1 } });
    expect((await stopCore(PORT, d)).foreign).toBe(true);
    expect(d.verify).not.toHaveBeenCalled();
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('ends a hung core that core.json vouches for', async () => {
    const d = fake(['foreign', 'foreign', 'stopped']);
    expect(await stopCore(PORT, d)).toEqual({ ok: true, foreign: false, message: 'Stopped (forced).' });
    expect(d.verify).toHaveBeenCalledWith(file.pid, file.startedAt, expect.any(Number));
    expect(d.kill).toHaveBeenCalledExactlyOnceWith(file.pid);
    expect(d.askToStop).not.toHaveBeenCalled();
  });

  it('does not end a process that reused the pid', async () => {
    const d = fake(['foreign'], { verified: false });
    expect((await stopCore(PORT, d)).foreign).toBe(true);
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('asks a running core to stop and does not query start times when it does', async () => {
    const d = fake(['running', 'running', 'stopped']);
    expect(await stopCore(PORT, d)).toEqual({ ok: true, foreign: false, message: 'Stopped.' });
    expect(d.askToStop).toHaveBeenCalledOnce();
    expect(d.readCoreFile).not.toHaveBeenCalled();
    expect(d.verify).not.toHaveBeenCalled();
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('ends a core that ignores the request when its pid matches core.json', async () => {
    const d = fake([...Array<Probe['state']>(30).fill('running'), 'stopped']);
    // Answers running until killed
    d.kill.mockImplementation(() => d.probe.mockResolvedValue({ state: 'stopped' }));
    expect(await stopCore(PORT, d)).toEqual({ ok: true, foreign: false, message: 'Stopped (forced).' });
    expect(d.verify).toHaveBeenCalledOnce();
    expect(d.kill).toHaveBeenCalledExactlyOnceWith(file.pid);
  });

  it('does not end anything when the running pid differs from core.json', async () => {
    const d = fake(['running'], { file: { ...file, pid: 999 } });
    const r = await stopCore(PORT, d);
    expect(r.ok).toBe(false);
    expect(r.message).toContain('pid does not match');
    expect(r.message).toContain(logFile());
    expect(d.verify).not.toHaveBeenCalled();
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('does not end anything without core.json', async () => {
    const d = fake(['running'], { file: null });
    const r = await stopCore(PORT, d);
    expect(r.ok).toBe(false);
    expect(r.message).toContain("is missing, so it can't be forced");
    expect(d.kill).not.toHaveBeenCalled();
  });

  it('fails with the log path when the port stays taken after the kill', async () => {
    const d = fake(['foreign']);
    const r = await stopCore(PORT, d);
    expect(d.kill).toHaveBeenCalledOnce();
    expect(r).toEqual({ ok: false, foreign: false, message: `The core on port ${PORT} did not stop. See ${logFile()}` });
  });

  it('gives every external call an explicit timeout and stays within 18 seconds', async () => {
    const d = fake(['running']);
    d.kill.mockImplementation(() => {});
    await stopCore(PORT, d);
    for (const [, ms] of d.probe.mock.calls) expect(ms).toBeGreaterThan(0);
    expect(d.askToStop.mock.calls[0]![1]).toBe(3000);
    expect(d.verify.mock.calls[0]![2]).toBe(5000);
    // Probes take no time here, so the fake clock is the waiting alone: 5 s for the stop, 3 s after the kill
    expect(d.now()).toBeLessThanOrEqual(8000);
  });
});

describe('stopCore with real processes', () => {
  const procs = new Procs();
  afterEach(() => procs.killAll());

  it('ends a core that hangs', async () => {
    const port = await freePort();
    const child = procs.spawn(process.execPath, [CLI, 'run', '--port', String(port)], { ...process.env, ALWEICE_HUB_TEST_HANG: '1' });
    expect(await until(() => readCoreFile()?.pid === child.pid, 15000)).toBe(true);
    // The hook hangs the core half a second after core.json is written
    await new Promise((r) => setTimeout(r, 1500));
    const started = Date.now();
    expect(await stopCore(port)).toEqual({ ok: true, foreign: false, message: 'Stopped (forced).' });
    expect(Date.now() - started).toBeLessThan(18000);
    expect(await until(() => !alive(child.pid!), 3000)).toBe(true);
  }, 40000);

  it('leaves another program on the port running', async () => {
    const port = await freePort();
    const server = `require('http').createServer((q, s) => s.end('{"name":"other"}')).listen(${port}, '127.0.0.1')`;
    const child = procs.spawn(process.execPath, ['-e', server], process.env);
    expect(await until(async () => (await probe(port)).state === 'foreign', 10000)).toBe(true);
    const r = await stopCore(port);
    expect(r).toEqual({ ok: true, foreign: true, message: `Not running. Port ${port} is used by another program.` });
    expect(alive(child.pid!)).toBe(true);
    expect((await probe(port)).state).toBe('foreign');
  }, 15000);
});

