import { existsSync } from 'node:fs';
import { request } from 'node:http';
import { afterEach, describe, expect, it } from 'vitest';
import { CLI, freePort, Procs, until } from '../test/helpers.ts';
import { STOP_HEADER } from './config.ts';
import { coreFilePath, readCoreFile } from './core-file.ts';
import { probe } from './probe.ts';
import { alive, verify } from './proc.ts';

const procs = new Procs();
afterEach(() => procs.killAll());

function askToStop(port: number): Promise<number> {
  return new Promise((resolve, reject) => {
    const req = request({ host: '127.0.0.1', port, method: 'POST', path: '/api/hub/stop', headers: { [STOP_HEADER]: '1' }, agent: false }, (res) => {
      res.resume();
      resolve(res.statusCode ?? 0);
    });
    req.on('error', reject);
    req.end();
  });
}

describe('run', () => {
  it('records itself in core.json and removes it when asked to stop', async () => {
    const port = await freePort();
    const child = procs.spawn(process.execPath, [CLI, 'run', '--port', String(port)], process.env);
    expect(await until(async () => (await probe(port)).state === 'running', 15000)).toBe(true);
    const file = readCoreFile();
    expect(file).toMatchObject({ pid: child.pid, port });
    expect(await verify(file!.pid, file!.startedAt)).toBe(true);

    const exited = new Promise((r) => child.once('exit', r));
    expect(await askToStop(port)).toBe(202);
    await exited;
    expect(existsSync(coreFilePath())).toBe(false);
    expect(alive(child.pid!)).toBe(false);
  }, 30000);
});
