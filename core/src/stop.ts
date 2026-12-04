import { request } from 'node:http';
import { DEFAULT_HOST, STOP_HEADER } from './config.ts';
import { probe } from './probe.ts';
import { serviceManager } from './service/index.ts';
import { waitFor } from './wait.ts';

const STOP_MS = 15000;
// The manager may not own the running core (e.g. it was started with `start` without a login item)
const MANAGER_MS = 5000;

function askToStop(port: number): Promise<void> {
  return new Promise((resolve) => {
    const req = request({ host: DEFAULT_HOST, port, method: 'POST', path: '/api/hub/stop', headers: { [STOP_HEADER]: '1' }, agent: false }, (res) => {
      res.resume();
      res.on('end', resolve);
      res.on('error', () => resolve());
    });
    req.setTimeout(STOP_MS, () => req.destroy());
    req.on('error', () => resolve());
    req.end();
  });
}

/** Stops the core on this port: through the service manager when it can, otherwise over HTTP */
export async function stopCore(port: number): Promise<{ ok: boolean; message: string }> {
  if ((await probe(port)).state !== 'running') return { ok: true, message: 'Not running.' };
  const manager = serviceManager();
  let stopped = false;
  if (await manager.available()) {
    const byManager = manager.stop();
    if (byManager) {
      try {
        await byManager;
        stopped = (await waitFor(port, 'stopped', MANAGER_MS)).state === 'stopped';
      } catch {
        // Not loaded or not owned by the manager; fall back to HTTP
      }
    }
  }
  if (!stopped) {
    await askToStop(port);
    stopped = (await waitFor(port, 'stopped', STOP_MS)).state === 'stopped';
  }
  return stopped ? { ok: true, message: 'Stopped.' } : { ok: false, message: `The core on port ${port} did not stop.` };
}
