import { probe, type Probe } from './probe.ts';

/** Probes until the state is reached or ms have passed; returns the last probe */
export async function waitFor(port: number, state: Probe['state'], ms: number): Promise<Probe> {
  const until = Date.now() + ms;
  for (;;) {
    const p = await probe(port);
    if (p.state === state || Date.now() >= until) return p;
    await new Promise((r) => setTimeout(r, 250));
  }
}
