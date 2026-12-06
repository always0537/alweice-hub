import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeClock, FakeChild } from '../../test/updater-fixtures.ts';
import { download, installerCommand, installerEnv, launchInstaller, tarFolder, type SpawnLike } from './update-install.ts';
import type { FetchLike } from './updater.ts';

const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});
const tempDir = () => {
  const d = mkdtempSync(join(tmpdir(), 'alweice-hub-test-install-'));
  dirs.push(d);
  return d;
};

describe('installerCommand', () => {
  const base = { dir: 'C:\\Temp\\alweice-hub-update-ab12', logDir: 'C:\\Users\\A B\\.alweice-hub\\logs' };

  it('runs Setup with progress and no questions on Windows, passing the port when there is one', () => {
    const file = `${base.dir}\\alweice-hub-0.3.0-win-x64.exe`;
    const withPort = installerCommand('win32', { ...base, file, port: 7801 });
    expect(withPort.command).toBe(file);
    expect(withPort.args).toEqual(['/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', `/LOG=${join(base.logDir, 'update-setup.log')}`, '/PORT=7801']);
    expect(withPort.args).not.toContain('/VERYSILENT');
    expect(installerCommand('win32', { ...base, file, port: null }).args.some((a) => a.startsWith('/PORT'))).toBe(false);
  });

  it("runs the new version's install.sh through /bin/sh on Linux, without setsid", () => {
    const dir = '/tmp/alweice-hub-update-ab12';
    const file = `${dir}/alweice-hub-0.3.0-linux-x64.tar.gz`;
    expect(installerCommand('linux', { file, dir, port: 7801, logDir: '/d/logs' })).toEqual({
      command: '/bin/sh',
      args: [join(dir, 'alweice-hub-0.3.0-linux-x64', 'install.sh'), '--port', '7801'],
    });
    const plain = installerCommand('linux', { file, dir, port: null, logDir: '/d/logs' });
    expect(plain.args).toHaveLength(1);
    expect([plain.command, ...plain.args].join(' ')).not.toContain('setsid');
  });

  it('runs the copied swap.sh through /bin/sh on macOS with the app, the dmg, this pid and the port', () => {
    const dir = '/tmp/alweice-hub-update-ab12';
    const o = { file: `${dir}/alweice-hub-0.3.0-mac-arm64.dmg`, dir, logDir: '/d/logs', swapScript: `${dir}/swap.sh`, appPath: '/Applications/Alweice Hub.app', pid: 4321 };
    expect(installerCommand('darwin', { ...o, port: 7801 })).toEqual({
      command: '/bin/sh',
      args: [`${dir}/swap.sh`, '/Applications/Alweice Hub.app', o.file, '4321', '--port', '7801'],
    });
    expect(installerCommand('darwin', { ...o, port: null }).args).toHaveLength(4);
    expect(() => installerCommand('darwin', { file: o.file, dir, logDir: '/d/logs', port: null })).toThrow();
  });

  it('names the top folder of the tar.gz after the file', () => {
    expect(tarFolder('/tmp/x/alweice-hub-0.3.0-linux-arm64.tar.gz')).toBe('alweice-hub-0.3.0-linux-arm64');
  });
});

describe('launchInstaller', () => {
  it('starts it detached, without the variables that make Electron run as Node, and lets go of it', () => {
    const calls: { command: string; args: string[]; options: Parameters<SpawnLike>[2] }[] = [];
    let unref = false;
    const spawn: SpawnLike = (command, args, options) => {
      calls.push({ command, args, options });
      const c = new FakeChild();
      c.unref = () => void (unref = true);
      return c as never;
    };
    launchInstaller({ command: '/bin/sh', args: ['x'] }, { spawn, env: { PATH: '/bin', ELECTRON_RUN_AS_NODE: '1', ALWEICE_HUB_LAUNCHER: '1' }, logFd: 3 });
    expect(calls[0]!.options).toMatchObject({ detached: true, stdio: ['ignore', 3, 3], env: { PATH: '/bin' } });
    expect(calls[0]!.options!.env).not.toHaveProperty('ELECTRON_RUN_AS_NODE');
    expect(calls[0]!.options!.env).not.toHaveProperty('ALWEICE_HUB_LAUNCHER');
    expect(unref).toBe(true);
    expect(installerEnv({ A: '1', ELECTRON_RUN_AS_NODE: '1' })).toEqual({ A: '1' });
  });
});

/** A response whose body sends these chunks, then ends, errors or stalls */
function streamed(chunks: Uint8Array[], end: 'end' | 'error' | 'stall' = 'end', status = 200): Response {
  let i = 0;
  const body = new ReadableStream<Uint8Array>({
    pull(c) {
      if (i < chunks.length) c.enqueue(chunks[i++]!);
      else if (end === 'end') c.close();
      else if (end === 'error') c.error(new Error('connection reset'));
      else return new Promise(() => {});
    },
  });
  return new Response(body, { status });
}

describe('download', () => {
  const bytes = Buffer.from('installer bytes');

  it('writes the file and returns its SHA-256 and size', async () => {
    const file = join(tempDir(), 'setup.exe');
    const clock = fakeClock();
    const fetch: FetchLike = async () => streamed([bytes.subarray(0, 5), bytes.subarray(5)]);
    const got = await download('http://127.0.0.1:7899/x', file, { fetch, timers: clock.timers, maxBytes: bytes.length });
    expect(got).toEqual({ sha256: createHash('sha256').update(bytes).digest('hex'), size: bytes.length });
    expect(readFileSync(file)).toEqual(bytes);
  });

  it('fails on a dropped connection, a wrong status, or more bytes than the manifest gives', async () => {
    const clock = fakeClock();
    const cases: [Response, RegExp][] = [
      [streamed([bytes], 'error'), /connection reset/],
      [streamed([], 'end', 404), /answered 404/],
      [streamed([bytes, bytes]), /larger than/],
    ];
    for (const [res, error] of cases) {
      const file = join(tempDir(), 'setup.exe');
      await expect(download('http://127.0.0.1:7899/x', file, { fetch: async () => res, timers: clock.timers, maxBytes: bytes.length })).rejects.toThrow(error);
    }
  });

  it('gives up after 60 seconds without data', async () => {
    const clock = fakeClock();
    const file = join(tempDir(), 'setup.exe');
    let asked = false;
    const fetch: FetchLike = async () => {
      asked = true;
      return streamed([bytes.subarray(0, 3)], 'stall');
    };
    let result = '';
    void download('http://127.0.0.1:7899/x', file, { fetch, timers: clock.timers, maxBytes: 100 }).then(
      () => (result = 'done'),
      (e: Error) => (result = e.message),
    );
    await vi.waitFor(() => expect(asked).toBe(true));
    await clock.advance(59000);
    expect(result).toBe('');
    await clock.advance(1000);
    await vi.waitFor(() => expect(result).toMatch(/no data for 60 s/));
  });

  it('stops when told to', async () => {
    const clock = fakeClock();
    const ac = new AbortController();
    let asked = false;
    const fetch: FetchLike = async () => {
      asked = true;
      return streamed([], 'stall');
    };
    const run = download('http://127.0.0.1:7899/x', join(tempDir(), 'f'), { fetch, timers: clock.timers, maxBytes: 100, signal: ac.signal });
    await vi.waitFor(() => expect(asked).toBe(true));
    ac.abort();
    await expect(run).rejects.toThrow(/stopped/);
  });
});
