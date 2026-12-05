import { request } from 'node:http';
import { utilityProcess, type UtilityProcess } from 'electron';
import type { Probe } from '../core-api.ts';
import { initialHealth, killMethod, onExit, onProbe, onStarted, ownProbe, PROBE_MS, shouldKill, takeLines, type Health } from './core-policy.ts';

const ANSWER_POLL_MS = 250;
const ANSWER_WAIT_MS = 15000;
const ASK_MS = 3000;
const STOP_WAIT_MS = 3000;
const KILL_WAIT_MS = 2000;

export type CoreProcessDeps = {
  /** The script forked as the core */
  entry: string;
  /** The port to fall back on when choosing one fails */
  defaultPort: number;
  env(port: number): NodeJS.ProcessEnv;
  /** The port for the next core */
  choosePort(): Promise<number>;
  probe(port: number): Promise<Probe>;
  stopHeader: string;
  log(text: string): void;
  /** The current core answered for the first time */
  onAnswered(port: number): void;
  /** Anything the window shows may have changed */
  onChange(): void;
};

export type CoreView = { port: number | null; probe: Probe | null; startFailed: boolean; alive: boolean };

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function askToStop(port: number, header: string): Promise<void> {
  return new Promise((resolve) => {
    const req = request({ host: '127.0.0.1', port, method: 'POST', path: '/api/hub/stop', headers: { [header]: '1' }, agent: false }, (res) => {
      res.resume();
      res.on('end', resolve);
      res.on('error', () => resolve());
    });
    const timer = setTimeout(() => req.destroy(), ASK_MS);
    req.on('close', () => {
      clearTimeout(timer);
      resolve();
    });
    req.on('error', () => resolve());
    req.end();
  });
}

/** Runs the core as a child of the app, restarts it when it ends or hangs, and stops it when the app quits */
export function coreProcess(d: CoreProcessDeps) {
  let child: UtilityProcess | null = null;
  let port: number | null = null;
  let health: Health = initialHealth();
  let lastProbe: Probe | null = null;
  let stopping = false;
  let restartTimer: NodeJS.Timeout | null = null;
  let pollTimer: NodeJS.Timeout | null = null;
  let polling = false;
  const exited = new Map<UtilityProcess, Promise<void>>();

  function kill(c: UtilityProcess): void {
    const method = killMethod(process.platform, c.pid);
    if (method === 'terminate') c.kill();
    else if (method === 'sigkill') {
      try {
        process.kill(c.pid!, 'SIGKILL');
      } catch {
        // Already gone
      }
    }
  }

  function answered(c: UtilityProcess, p: Probe): void {
    const first = !health.answered;
    health = onProbe(health, p.state === 'running', Date.now());
    if (first && health.answered && c === child && port !== null) d.onAnswered(port);
  }

  async function waitAnswer(c: UtilityProcess, p: number): Promise<void> {
    const end = Date.now() + ANSWER_WAIT_MS;
    while (c === child && !health.answered && !stopping && Date.now() < end) {
      const r = ownProbe(await d.probe(p), c.pid);
      if (c !== child || stopping) return;
      if (r.state === 'running') {
        lastProbe = r;
        answered(c, r);
        d.onChange();
        return;
      }
      await sleep(ANSWER_POLL_MS);
    }
  }

  function exitedFor(c: UtilityProcess, code: number): void {
    if (c !== child) return;
    child = null;
    // Until the next probe the window shows it as not running, not as the core that just ended
    lastProbe = { state: 'stopped' };
    if (stopping) return;
    const r = onExit(health, Date.now());
    const wasFailed = health.startFailed;
    health = r.health;
    d.log(`desktop app: the core ended (code ${code}); starting it again in ${r.delay / 1000} s`);
    if (health.startFailed && !wasFailed) d.log('desktop app: the core keeps ending before it answers; still trying');
    restartTimer = setTimeout(() => {
      restartTimer = null;
      void start();
    }, r.delay);
    d.onChange();
  }

  async function start(): Promise<void> {
    if (stopping || child) return;
    let p: number;
    try {
      p = await d.choosePort();
    } catch (e) {
      d.log(`desktop app: could not pick a port for the core: ${e instanceof Error ? e.message : String(e)}`);
      p = port ?? d.defaultPort;
    }
    if (stopping || child) return;
    port = p;
    const c = utilityProcess.fork(d.entry, [], { stdio: 'pipe', env: d.env(p), serviceName: 'Alweice Hub Core' });
    child = c;
    health = onStarted(health, Date.now());
    exited.set(
      c,
      new Promise((resolve) =>
        c.once('exit', (code) => {
          exited.delete(c);
          exitedFor(c, code);
          resolve();
        }),
      ),
    );
    // Chunks do not end at line ends; each stream logs whole lines
    for (const stream of [c.stdout, c.stderr]) {
      let pending = '';
      // Decodes across chunks, so a UTF-8 character split between two stays whole
      stream?.setEncoding('utf8');
      stream?.on('data', (chunk: string) => {
        const t = takeLines(pending, chunk);
        pending = t.pending;
        if (t.lines) d.log(t.lines);
      });
      stream?.on('end', () => pending && d.log(pending));
    }
    c.once('spawn', () => d.log(`desktop app: started the core (pid ${c.pid}, port ${p})`));
    // A fatal V8 error in the core; its exit follows and restarts it
    c.on('error', (type, location) => d.log(`desktop app: the core failed: ${type} at ${location}`));
    d.onChange();
    void waitAnswer(c, p);
  }

  async function poll(): Promise<void> {
    if (polling || stopping || port === null) return;
    polling = true;
    try {
      const c = child;
      const p = port;
      const r = ownProbe(await d.probe(p), c?.pid);
      // A restart may have moved the core while this probe ran
      if (stopping || p !== port || c !== child) return;
      lastProbe = r;
      if (c && c === child) {
        answered(c, r);
        if (shouldKill(health.misses)) {
          d.log(`desktop app: the core (pid ${c.pid}) did not answer ${health.misses} times; ending it`);
          kill(c);
        }
      }
      d.onChange();
    } finally {
      polling = false;
    }
  }

  return {
    start(): void {
      void start();
      pollTimer ??= setInterval(() => void poll(), PROBE_MS);
    },

    view(): CoreView {
      return { port, probe: lastProbe, startFailed: health.startFailed, alive: child !== null };
    },

    /** No more probes or restarts */
    halt(): void {
      stopping = true;
      if (restartTimer) clearTimeout(restartTimer);
      if (pollTimer) clearInterval(pollTimer);
    },

    /** Asks the core to stop, forces it when it has not ended 3 seconds later and waits at most 2 more; no restarts after this */
    async stop(): Promise<void> {
      this.halt();
      const c = child;
      if (!c) return;
      const done = exited.get(c) ?? Promise.resolve();
      // Only a port where the child itself answered: anything else there is not the app's to stop
      if (port !== null && lastProbe?.state === 'running') void askToStop(port, d.stopHeader);
      await Promise.race([done, sleep(STOP_WAIT_MS)]);
      if (exited.has(c)) {
        d.log(`desktop app: the core (pid ${c.pid}) did not stop; ending it`);
        kill(c);
        await Promise.race([done, sleep(KILL_WAIT_MS)]);
      }
    },
  };
}

export type CoreProcess = ReturnType<typeof coreProcess>;
