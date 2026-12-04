import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { alive, Apps, hub, kill, PORT, portFree, until, type User } from './helpers.ts';

const apps = new Apps();

afterEach(async () => {
  await apps.cleanup();
  await until(() => portFree(PORT), 10000);
});

async function coreUp(port = PORT, ms = 30000): Promise<number> {
  let pid = 0;
  const ok = await until(async () => {
    pid = (await hub(port))?.pid ?? 0;
    return pid > 0;
  }, ms);
  if (!ok) throw new Error(`no core answered on ${port} within ${ms} ms`);
  return pid;
}

/** The times of the app's "starting the core" lines in hub.log */
const starts = (u: User) =>
  u
    .log()
    .split('\n')
    .filter((l) => l.includes('desktop app: started the core'))
    .map((l) => Date.parse(l.slice(0, l.indexOf(' '))));

describe('the core is part of the app', () => {
  it('ends within 5 seconds after the app is killed', async () => {
    const u = apps.user();
    const app = apps.start(u, ['--port', String(PORT)]);
    const core = await coreUp();
    kill(app.pid!);
    expect(await until(() => !alive(core), 5000)).toBe(true);
  });

  it('O1: whether utilityProcess alone ends the core with a killed app (recorded, not judged)', async () => {
    const u = apps.user({ ALWEICE_HUB_TEST_NO_PARENT_PID: '1' });
    const app = apps.start(u, ['--port', String(PORT)]);
    const core = await coreUp();
    apps.track(core);
    const killedAt = Date.now();
    kill(app.pid!);
    const gone = await until(() => !alive(core), 5000, 100);
    const after = ((Date.now() - killedAt) / 1000).toFixed(1);
    console.log(`O1 (${process.platform}): ${gone ? `the core ended ${after} s after the app was killed` : 'the core was still running 5 s after the app was killed'}`);
  });

  it('starts a core that ended again within 10 seconds', async () => {
    const u = apps.user();
    apps.start(u, ['--port', String(PORT)]);
    const first = await coreUp();
    kill(first);
    const next = await coreUp(PORT, 10000);
    expect(next).not.toBe(first);
  });

  it('forces a hung core after three missed probes and starts another', async () => {
    const u = apps.user({ ALWEICE_HUB_TEST_HANG: '1' });
    apps.start(u, ['--port', String(PORT)]);
    expect(await until(() => u.corePid() !== null, 30000)).toBe(true);
    const first = u.corePid()!;
    const hungAt = Date.now();
    expect(await until(() => u.corePid() !== null && u.corePid() !== first, 40000, 500)).toBe(true);
    const after = (Date.now() - hungAt) / 1000;
    // Three probes 5 seconds apart, each waiting up to 2 seconds for an answer
    expect(after).toBeGreaterThan(9);
    // On macOS and Linux this shows SIGKILL got through: SIGTERM never reaches a stuck event loop
    expect(alive(first)).toBe(false);
    expect(u.log()).toContain(`the core (pid ${first}) did not answer 3 times; ending it`);
  });

  it('keeps running and backs off when the core ends before it answers', async () => {
    const u = apps.user({ ALWEICE_HUB_TEST_CORE_ENTRY: join(import.meta.dirname, 'fixtures', 'crash-core.mjs') });
    const app = apps.start(u, ['--port', String(PORT)]);
    expect(await until(() => u.log().includes('the core keeps ending before it answers'), 30000, 500)).toBe(true);
    expect(alive(app.pid)).toBe(true);
    const t = starts(u);
    expect(t.length).toBeGreaterThanOrEqual(3);
    const gaps = [t[1]! - t[0]!, t[2]! - t[1]!];
    // 1 s, then 2 s, plus the time each start takes
    expect(gaps[0]).toBeGreaterThanOrEqual(900);
    expect(gaps[1]).toBeGreaterThan(gaps[0]!);
    // The third ending is when it reports the failure, not before
    const failedAt = u.log().split('\n').findIndex((l) => l.includes('keeps ending'));
    const endings = u.log().split('\n').slice(0, failedAt).filter((l) => l.includes('the core ended')).length;
    expect(endings).toBe(3);
  });
});
