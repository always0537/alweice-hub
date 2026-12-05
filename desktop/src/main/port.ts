import { createServer } from 'node:net';
import type { Probe, StopResult } from '../core-api.ts';
import { portStep, type PortProbe } from './port-policy.ts';

/** A port nothing listens on now: listens on 127.0.0.1 port 0 and closes again */
export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const s = createServer();
    s.once('error', reject);
    s.listen(0, '127.0.0.1', () => {
      const address = s.address();
      const port = typeof address === 'object' && address ? address.port : 0;
      s.close(() => (port > 0 ? resolve(port) : reject(new Error('no port was assigned'))));
    });
  });
}

export type PortDeps = {
  probe(port: number): Promise<Probe>;
  stopCore(port: number): Promise<StopResult>;
  freePort(): Promise<number>;
  log(text: string): void;
};

/** The port for the next core: the --port one, else the default unless another program holds it */
export async function choosePort(fixed: number | null, defaultPort: number, d: PortDeps): Promise<number> {
  let probe: PortProbe | undefined;
  let stop: StopResult | undefined;
  for (;;) {
    switch (portStep({ fixed: fixed !== null, probe, stop })) {
      case 'fixed':
        return fixed!;
      case 'default':
        return defaultPort;
      case 'probe':
        probe = (await d.probe(defaultPort)).state;
        break;
      case 'stop':
        stop = await d.stopCore(defaultPort);
        if (!stop.foreign) d.log(`desktop app: port ${defaultPort}: ${stop.message}`);
        break;
      case 'free': {
        const port = await d.freePort();
        d.log(`desktop app: port ${defaultPort} is used by another program; the core uses ${port}`);
        return port;
      }
    }
  }
}
