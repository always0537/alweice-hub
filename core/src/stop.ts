import { request } from 'node:http';
import { DEFAULT_HOST, STOP_HEADER, logFile } from './config.ts';
import { coreFilePath, readCoreFile, type CoreFile } from './core-file.ts';
import { probe, PROBE_MS, type Probe } from './probe.ts';
import { kill, QUERY_MS, verify } from './proc.ts';
import { waitFor } from './wait.ts';

// `stop` has to give an answer within the time someone will wait at a prompt. Worst case, a core that
// ignores the stop request: probe 2 + request 3 + wait 5 + start-time query 5 + wait after kill 3 = 18 s.
const ASK_MS = 3000;
const STOP_WAIT_MS = 5000;
const POLL_MS = 500;
const VERIFY_MS = QUERY_MS;
const KILL_WAIT_MS = 3000;

export type StopResult = { ok: boolean; foreign: boolean; message: string };

export const STOPPED_FORCED = 'Stopped (forced).';

export type StopDeps = {
  probe(port: number, timeoutMs: number): Promise<Probe>;
  readCoreFile(): CoreFile | null;
  verify(pid: number, startedAt: string, timeoutMs: number): Promise<boolean>;
  kill(pid: number): void;
  askToStop(port: number, timeoutMs: number): Promise<void>;
  sleep(ms: number): Promise<void>;
  now(): number;
};

function askToStop(port: number, timeoutMs: number): Promise<void> {
  return new Promise((resolve) => {
    const req = request({ host: DEFAULT_HOST, port, method: 'POST', path: '/api/hub/stop', headers: { [STOP_HEADER]: '1' }, agent: false }, (res) => {
      res.resume();
      res.on('end', resolve);
      res.on('error', () => resolve());
    });
    const timer = setTimeout(() => req.destroy(), timeoutMs);
    req.on('close', () => {
      clearTimeout(timer);
      resolve();
    });
    req.on('error', () => resolve());
    req.end();
  });
}

const realDeps: StopDeps = {
  probe,
  readCoreFile,
  verify: (pid, startedAt, timeoutMs) => verify(pid, startedAt, undefined, timeoutMs),
  kill,
  askToStop,
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  now: Date.now,
};

/**
 * Stops the core on this port: asks it over HTTP, and when it does not stop, ends its process. Only a
 * process recorded in this user's core.json for this port, started when the file says, is ever ended.
 */
export async function stopCore(port: number, deps: StopDeps = realDeps): Promise<StopResult> {
  const log = logFile();
  const first = await deps.probe(port, PROBE_MS);
  if (first.state === 'stopped') return { ok: true, foreign: false, message: 'Not running.' };

  const force = async (pid: number): Promise<StopResult> => {
    deps.kill(pid);
    const after = await waitFor(port, 'stopped', KILL_WAIT_MS, POLL_MS, deps);
    return after.state === 'stopped'
      ? { ok: true, foreign: false, message: STOPPED_FORCED }
      : { ok: false, foreign: false, message: `The core on port ${port} did not stop. See ${log}` };
  };

  if (first.state === 'foreign') {
    // A core that hangs still accepts connections but never answers, which probes as foreign
    const file = deps.readCoreFile();
    if (file && file.port === port && (await deps.verify(file.pid, file.startedAt, VERIFY_MS))) return force(file.pid);
    return { ok: true, foreign: true, message: `Not running. Port ${port} is used by another program.` };
  }

  await deps.askToStop(port, ASK_MS);
  if ((await waitFor(port, 'stopped', STOP_WAIT_MS, POLL_MS, deps)).state === 'stopped') return { ok: true, foreign: false, message: 'Stopped.' };

  const file = deps.readCoreFile();
  if (!file) {
    return { ok: false, foreign: false, message: `The core on port ${port} did not stop, and ${coreFilePath()} is missing, so it can't be forced. See ${log}` };
  }
  if (file.port !== port || file.pid !== first.pid) {
    return { ok: false, foreign: false, message: `The core on port ${port} did not stop, and its pid does not match ${coreFilePath()}. See ${log}` };
  }
  if (!(await deps.verify(file.pid, file.startedAt, VERIFY_MS))) {
    return { ok: false, foreign: false, message: `The core on port ${port} did not stop. See ${log}` };
  }
  return force(file.pid);
}
