import { spawn } from 'node:child_process';
import { createServer, type Server } from 'node:http';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { alive, Apps, evaluate, hub, PORT, portFree, REPO, until, windows, type User } from './helpers.ts';

const apps = new Apps();
let occupier: Server | null = null;

afterEach(async () => {
  if (occupier) await new Promise((r) => occupier!.close(r));
  occupier = null;
  await apps.cleanup();
  await until(() => portFree(PORT), 10000);
});

/** Another program on the port: it answers /api/hub with JSON that is not a core's */
async function occupy(port: number): Promise<void> {
  occupier = createServer((_req, res) => {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ name: 'something-else' }));
  });
  await new Promise<void>((resolve) => occupier!.listen(port, '127.0.0.1', resolve));
}

/** The port the app recorded once its core answered */
async function recordedPort(u: User): Promise<number> {
  expect(await until(() => u.desktopFile()?.port != null, 30000)).toBe(true);
  return u.desktopFile()!.port!;
}

describe('the core moves off a default port another program holds', () => {
  it('uses a free port and records it, then goes back to the default port once it is free', async () => {
    await occupy(PORT);
    const u = apps.user({ ALWEICE_HUB_TEST_DEFAULT_PORT: String(PORT) });
    const app = apps.start(u, ['--background']);
    const port = await recordedPort(u);
    console.log(`desktop.json with ${PORT} taken: ${JSON.stringify(u.desktopFile())}`);
    expect(port).not.toBe(PORT);
    const info = await hub(port);
    expect(info?.dataDir).toBe(u.dir);
    expect(u.log()).toContain(`port ${PORT} is used by another program; the core uses ${port}`);

    // Quit, free the port, start again
    const quit = apps.start(u, ['--quit']);
    await new Promise((r) => quit.once('exit', r));
    expect(await until(() => !alive(app.pid), 10000)).toBe(true);
    await new Promise((r) => occupier!.close(r));
    occupier = null;

    apps.start(u, ['--background']);
    expect(await until(() => u.desktopFile()?.port === PORT, 30000)).toBe(true);
    expect((await hub(PORT))?.dataDir).toBe(u.dir);
  });

  it('shows the port it moved to in the window', async () => {
    await occupy(PORT);
    const u = apps.user({ ALWEICE_HUB_TEST_DEFAULT_PORT: String(PORT) });
    apps.start(u, ['--remote-debugging-port=9302', '--remote-allow-origins=*']);
    const port = await recordedPort(u);
    let text: string | undefined;
    expect(
      await until(async () => {
        if ((await windows(9302)).length === 0) return false;
        text = await evaluate(9302, 'document.body.innerText');
        return text?.includes('The core is running') ?? false;
      }, 20000),
    ).toBe(true);
    console.log(`window with ${PORT} taken: ${JSON.stringify(text)}`);
    expect(text).toContain(`http://127.0.0.1:${port}`);
  });

  it("takes the default port back from this user's hung core instead of moving", async () => {
    const u = apps.user({ ALWEICE_HUB_TEST_DEFAULT_PORT: String(PORT) });
    const env: NodeJS.ProcessEnv = { ...u.env, ALWEICE_HUB_TEST_HANG: '1' };
    const hung = spawn(process.execPath, [join(REPO, 'core', 'dist', 'cli.js'), 'run', '--port', String(PORT)], { env, stdio: 'ignore', windowsHide: true });
    apps.track(hung.pid);
    expect(await until(() => u.corePid() === hung.pid, 15000)).toBe(true);

    apps.start(u, ['--background']);
    expect(await until(() => !alive(hung.pid), 30000)).toBe(true);
    expect(await recordedPort(u)).toBe(PORT);
    const info = await hub(PORT);
    expect(info?.dataDir).toBe(u.dir);
    expect(info?.pid).not.toBe(hung.pid);
  });
});
