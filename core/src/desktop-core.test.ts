import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { DIST, freePort, Procs, sleep, until } from '../test/helpers.ts';
import { probe } from './probe.ts';
import { alive, kill } from './proc.ts';

const ENTRY = `${DIST}desktop-core.js`;
const procs = new Procs();
afterEach(() => procs.killAll());

const tempData = () => mkdtempSync(join(tmpdir(), 'alweice-hub-test-desktop-core-'));

/** A stand-in for the desktop app: starts the core as its child, prints the core's pid, and stays */
function startParent(env: NodeJS.ProcessEnv, watch: boolean) {
  const script = `
    const { spawn } = require('node:child_process');
    const env = { ...process.env${watch ? ', ALWEICE_HUB_PARENT_PID: String(process.pid)' : ''} };
    // Detached: measured on Windows, a child spawned without it ended together with this process
    const core = spawn(process.execPath, [${JSON.stringify(ENTRY)}], { env, stdio: 'ignore', detached: true });
    console.log(core.pid);
    setInterval(() => {}, 1000);
  `;
  const parent = procs.spawn(process.execPath, ['-e', script], env);
  const corePid = new Promise<number>((resolve) => parent.stdout!.once('data', (d: Buffer) => resolve(Number(String(d).trim()))));
  return { parent, corePid };
}

function exitCode(env: NodeJS.ProcessEnv): Promise<number | null> {
  const child = procs.spawn(process.execPath, [ENTRY], env);
  return new Promise((resolve) => child.once('exit', (code) => resolve(code)));
}

describe('desktop-core.js', () => {
  it('ends within 5 seconds after its parent is killed', async () => {
    const data = tempData();
    const port = await freePort();
    const { parent, corePid } = startParent({ ...process.env, HUB_DATA_DIR: data, ALWEICE_HUB_PORT: String(port) }, true);
    const pid = await corePid;
    procs.add(pid);
    expect(await until(async () => (await probe(port)).state !== 'stopped', 15000)).toBe(true);
    expect(await until(() => existsSync(join(data, 'core.json')), 5000)).toBe(true);

    kill(parent.pid!);
    const killed = Date.now();
    expect(await until(async () => (await probe(port)).state === 'stopped', 5000)).toBe(true);
    expect(Date.now() - killed).toBeLessThan(5000);
    expect(await until(() => !existsSync(join(data, 'core.json')), 1000)).toBe(true);
    expect(await until(() => !alive(pid), 2000)).toBe(true);
  }, 30000);

  it('keeps running without a parent to watch', async () => {
    const data = tempData();
    const port = await freePort();
    const { parent, corePid } = startParent({ ...process.env, HUB_DATA_DIR: data, ALWEICE_HUB_PORT: String(port) }, false);
    const pid = await corePid;
    procs.add(pid);
    expect(await until(async () => (await probe(port)).state !== 'stopped', 15000)).toBe(true);
    kill(parent.pid!);
    await sleep(2500);
    expect(alive(pid)).toBe(true);
    expect((await probe(port)).state).not.toBe('stopped');
  }, 30000);

  it('exits 1 and logs a bad port', async () => {
    const data = tempData();
    expect(await exitCode({ ...process.env, HUB_DATA_DIR: data, ALWEICE_HUB_PORT: 'abc' })).toBe(1);
    expect(readFileSync(join(data, 'logs', 'hub.log'), 'utf8')).toContain('ALWEICE_HUB_PORT must be a number from 1 to 65535, not "abc"');
  }, 15000);

  it('exits 1 and logs a port that is taken', async () => {
    const data = tempData();
    const port = await freePort();
    const holder = procs.spawn(process.execPath, ['-e', `require('net').createServer().listen(${port}, '127.0.0.1')`], process.env);
    expect(await until(async () => (await probe(port)).state !== 'stopped', 10000)).toBe(true);
    expect(await exitCode({ ...process.env, HUB_DATA_DIR: data, ALWEICE_HUB_PORT: String(port) })).toBe(1);
    expect(readFileSync(join(data, 'logs', 'hub.log'), 'utf8')).toContain(`port ${port} is used by another program`);
    expect(alive(holder.pid!)).toBe(true);
  }, 15000);
});
