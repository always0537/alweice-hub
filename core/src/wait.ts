import { probe, PROBE_MS, type Probe } from './probe.ts';

export type WaitDeps = {
  probe(port: number, timeoutMs: number): Promise<Probe>;
  sleep(ms: number): Promise<void>;
  now(): number;
};

const realWait: WaitDeps = { probe, sleep: (ms) => new Promise((r) => setTimeout(r, ms)), now: Date.now };

/** Probes until the state is reached or ms have passed, probing included; returns the last probe */
export async function waitFor(port: number, state: Probe['state'], ms: number, intervalMs = 250, deps: WaitDeps = realWait): Promise<Probe> {
  const until = deps.now() + ms;
  for (;;) {
    const p = await deps.probe(port, Math.max(1, Math.min(PROBE_MS, until - deps.now())));
    const left = until - deps.now();
    if (p.state === state || left <= 0) return p;
    await deps.sleep(Math.min(intervalMs, left));
  }
}
