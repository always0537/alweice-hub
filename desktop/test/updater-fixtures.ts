// Shared by the updater's tests: a signing key, manifests, a clock the test moves and an in-memory update.json
import { createHash, generateKeyPairSync } from 'node:crypto';
import { EventEmitter } from 'node:events';
import { isNewer } from '../../core/src/semver.ts';
import { buildPayload, installerName, PLATFORM_KEYS, platformKey, signManifest, verifyManifest, type ManifestFile, type PlatformKey } from '../../core/src/update-manifest.ts';
import type { UpdateFile } from '../src/core-api.ts';
import type { Timers } from '../src/main/updater.ts';

const { publicKey, privateKey } = generateKeyPairSync('ed25519');
export const PUB = publicKey.export({ type: 'spki', format: 'pem' }) as string;
export const PRIV = privateKey.export({ type: 'pkcs8', format: 'pem' }) as string;
export const BASE = 'http://127.0.0.1:7899/';
export const MANIFEST_URL = `${BASE}latest/download/update-manifest.json`;
export const HOUR = 60 * 60 * 1000;
export const START = Date.parse('2026-12-06T00:00:00Z');

export function files(version: string, drop?: PlatformKey): Record<PlatformKey, ManifestFile> {
  const all = Object.fromEntries(PLATFORM_KEYS.map((k) => [k, { name: installerName(version, k), sha256: 'a'.repeat(64), size: 3 }]));
  if (drop) delete all[drop];
  return all as Record<PlatformKey, ManifestFile>;
}

export const manifestText = (version: string, over: { schema?: number; drop?: PlatformKey; key?: string } = {}): string => {
  let payload = buildPayload(version, files(version));
  if (over.schema !== undefined) payload = payload.replace('"schema":1', `"schema":${over.schema}`);
  if (over.drop) {
    const p = JSON.parse(payload);
    delete p.files[over.drop];
    payload = JSON.stringify(p);
  }
  return JSON.stringify(signManifest(payload, over.key ?? PRIV));
};

/** setTimeout and setInterval on a clock the test moves */
export function fakeClock(start = START) {
  let t = start;
  let id = 0;
  const tasks = new Map<number, { at: number; f: () => void; every?: number }>();
  const timers: Timers = {
    setTimeout: (f, ms) => (tasks.set(++id, { at: t + ms, f }), id),
    clearTimeout: (h) => void tasks.delete(h as number),
    setInterval: (f, ms) => (tasks.set(++id, { at: t + ms, f, every: ms }), id),
    clearInterval: (h) => void tasks.delete(h as number),
  };
  const flush = async () => {
    for (let i = 0; i < 20; i++) await new Promise((r) => setImmediate(r));
  };
  return {
    timers,
    now: () => new Date(t),
    pending: () => tasks.size,
    /** Runs every timer due within ms, in order */
    async advance(ms: number) {
      const end = t + ms;
      for (;;) {
        let next: [number, { at: number; f: () => void; every?: number }] | null = null;
        for (const e of tasks) if (e[1].at <= end && (!next || e[1].at < next[1].at)) next = e;
        if (!next) break;
        const [key, task] = next;
        t = task.at;
        if (task.every) task.at += task.every;
        else tasks.delete(key);
        task.f();
        await flush();
      }
      t = end;
      await flush();
    },
    /** Moves the clock without running timers, like a machine asleep */
    jump(ms: number) {
      t += ms;
      for (const task of tasks.values()) if (task.at < t) task.at = t;
    },
    flush,
  };
}

export function fakeCore(initial: UpdateFile = {}) {
  let data: UpdateFile = { ...initial };
  return {
    readUpdateFile: () => ({ ...data }),
    writeUpdateFile: (patch: Partial<UpdateFile>) => (data = { ...data, ...patch }),
    verifyManifest,
    platformKey,
    isNewer,
    logDir: '/data/logs',
    get data() {
      return data;
    },
  };
}


/** A manifest that gives these bytes as every platform's installer */
export function manifestFor(version: string, bytes: Buffer, over: { size?: number; sha256?: string } = {}): string {
  const sha256 = over.sha256 ?? createHash('sha256').update(bytes).digest('hex');
  const all = Object.fromEntries(PLATFORM_KEYS.map((k) => [k, { name: installerName(version, k), sha256, size: over.size ?? bytes.length }]));
  return JSON.stringify(signManifest(buildPayload(version, all as Record<PlatformKey, ManifestFile>), PRIV));
}

/** A started installer the test ends by hand */
export class FakeChild extends EventEmitter {
  exitCode: number | null = null;
  signalCode: string | null = null;
  unref(): void {}
  end(code: number): void {
    this.exitCode = code;
    this.emit('exit', code, null);
  }
}
