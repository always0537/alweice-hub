import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { alive, Apps, evaluate, hub, PORT, portFree, postStop, sleep, until, windows, type User } from './helpers.ts';

const apps = new Apps();
const DEBUG = 9301;

afterEach(async () => {
  await apps.cleanup();
  await until(() => portFree(PORT), 10000);
});

async function coreUp(): Promise<number> {
  let pid = 0;
  const ok = await until(async () => {
    pid = (await hub(PORT))?.pid ?? 0;
    return pid > 0;
  }, 30000);
  if (!ok) throw new Error(`no core answered on ${PORT}`);
  return pid;
}

const windowCount = async () => (await windows(DEBUG)).length;

/** Starts a copy that finds the running one and leaves; returns its exit code */
async function second(u: User, args: string[]): Promise<number | null> {
  const c = apps.start(u, args);
  return new Promise((resolve) => {
    if (c.exitCode !== null) resolve(c.exitCode);
    c.once('exit', (code) => resolve(code));
  });
}

async function quitAndCheck(u: User, appPid: number, corePid: number): Promise<void> {
  expect(await second(u, ['--quit'])).toBe(0);
  expect(await until(() => !alive(appPid), 10000)).toBe(true);
  expect(await until(() => !alive(corePid), 5000)).toBe(true);
}

describe('the app runs until it is told to quit', () => {
  it('keeps running with its core after the window closes', async () => {
    const u = apps.user();
    const app = apps.start(u, ['--port', String(PORT), `--remote-debugging-port=${DEBUG}`, '--remote-allow-origins=*']);
    const core = await coreUp();
    // Once the page has loaded, its title is the state's
    expect(await until(async () => (await windows(DEBUG)).some((p) => p.title !== 'Alweice Hub' && !p.url.startsWith('about:')), 15000)).toBe(true);
    await evaluate(DEBUG, 'window.close()');
    expect(await until(async () => (await windowCount()) === 0, 10000)).toBe(true);
    await sleep(2000);
    expect(alive(app.pid)).toBe(true);
    expect((await hub(PORT))?.pid).toBe(core);

    await quitAndCheck(u, app.pid!, core);
    expect(u.desktopFile()).toMatchObject({ pid: null, port: null, windowOpen: false });
  });

  it('--quit ends the app and its core and records the open window', async () => {
    const u = apps.user();
    const app = apps.start(u, ['--port', String(PORT), `--remote-debugging-port=${DEBUG}`, '--remote-allow-origins=*']);
    const core = await coreUp();
    expect(await until(async () => (await windowCount()) === 1, 15000)).toBe(true);
    expect(u.desktopFile()).toMatchObject({ pid: app.pid, windowOpen: false });
    expect(typeof u.desktopFile()?.startedAt).toBe('string');

    await quitAndCheck(u, app.pid!, core);
    expect(u.desktopFile()).toMatchObject({ pid: null, port: null, windowOpen: true });
  });

  it('--background shows no window; opening it again shows one, and only one', async () => {
    const u = apps.user();
    const app = apps.start(u, ['--background', '--port', String(PORT), `--remote-debugging-port=${DEBUG}`]);
    const core = await coreUp();
    await sleep(2000);
    expect(await windowCount()).toBe(0);

    expect(await second(u, ['--port', String(PORT)])).toBe(0);
    expect(await until(async () => (await windowCount()) === 1, 10000)).toBe(true);
    expect(await second(u, ['--port', String(PORT)])).toBe(0);
    await sleep(2000);
    expect(await windowCount()).toBe(1);
    // A login item or alweice-hub start for the running app does nothing
    expect(await second(u, ['--background', '--port', String(PORT)])).toBe(0);
    await sleep(1000);
    expect(await windowCount()).toBe(1);
    expect(alive(app.pid)).toBe(true);

    await quitAndCheck(u, app.pid!, core);
  });

  for (const windowOpen of [true, false]) {
    it(`--resume ${windowOpen ? 'opens' : 'does not open'} the window when it was ${windowOpen ? 'open' : 'closed'} at quit`, async () => {
      const u = apps.user();
      mkdirSync(u.dir, { recursive: true });
      writeFileSync(join(u.dir, 'desktop.json'), JSON.stringify({ app: 'x', pid: null, startedAt: null, port: null, windowOpen }));
      const app = apps.start(u, ['--resume', '--port', String(PORT), `--remote-debugging-port=${DEBUG}`]);
      const core = await coreUp();
      if (windowOpen) expect(await until(async () => (await windowCount()) === 1, 15000)).toBe(true);
      else {
        await sleep(3000);
        expect(await windowCount()).toBe(0);
      }
      await quitAndCheck(u, app.pid!, core);
    });
  }

  it('ignores a stop request without the stop header', async () => {
    const u = apps.user();
    const app = apps.start(u, ['--background', '--port', String(PORT)]);
    const core = await coreUp();
    expect(await postStop(PORT)).toBe(403);
    await sleep(2000);
    expect(alive(app.pid)).toBe(true);
    expect((await hub(PORT))?.pid).toBe(core);
  });
});

describe('the tray icon', () => {
  it('is created when the app starts in the background, and --quit still ends the app', async () => {
    const u = apps.user();
    const app = apps.start(u, ['--background', '--port', String(PORT)]);
    const core = await coreUp();
    await sleep(2000);
    expect(u.log()).not.toContain('could not create the tray icon');
    await quitAndCheck(u, app.pid!, core);
  });
});
