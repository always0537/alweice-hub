// Stands in for the desktop app in tests of desktop-commands.ts: `--background [--port n]` and `--quit`.
// FAKE_APP_IGNORE_QUIT=1: the running copy ignores --quit (a hung app).
// FAKE_APP_NO_START=1: --background exits at once (no desktop to start on).
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { get, request } from 'node:http';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const dataDir = process.env.HUB_DATA_DIR;
if (!dataDir) throw new Error('HUB_DATA_DIR must be set');
const file = join(dataDir, 'desktop.json');
const quitFile = join(dataDir, 'quit-request');
const core = fileURLToPath(new URL('../dist/desktop-core.js', import.meta.url));
const args = process.argv.slice(2);

function read() {
  try {
    return JSON.parse(readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

function write(patch) {
  const next = { app: process.argv[1], pid: null, startedAt: null, port: null, windowOpen: false, ...read(), ...patch };
  mkdirSync(dataDir, { recursive: true });
  writeFileSync(`${file}.tmp`, JSON.stringify(next));
  renameSync(`${file}.tmp`, file);
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === 'EPERM';
  }
}

const answers = (port) =>
  new Promise((resolve) => {
    const req = get({ host: '127.0.0.1', port, path: '/api/hub', agent: false }, (res) => {
      res.resume();
      resolve(res.statusCode === 200);
    });
    req.setTimeout(1000, () => req.destroy());
    req.on('error', () => resolve(false));
  });

const askToStop = (port) =>
  new Promise((resolve) => {
    const req = request({ host: '127.0.0.1', port, method: 'POST', path: '/api/hub/stop', headers: { 'x-alweice-hub-stop': '1' }, agent: false }, (res) => {
      res.resume();
      resolve();
    });
    req.on('error', () => resolve());
    req.end();
  });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

if (args.includes('--quit')) {
  writeFileSync(quitFile, '');
  process.exit(0);
}

if (args.includes('--background')) {
  if (process.env.FAKE_APP_NO_START === '1') process.exit(0);
  const current = read();
  // The single-instance lock: a second copy leaves at once
  if (current?.pid && alive(current.pid)) process.exit(0);
  rmSync(quitFile, { force: true });
  const i = args.indexOf('--port');
  if (i < 0) throw new Error('Tests must pass --port: the default 7800 belongs to the real core');
  const port = Number(args[i + 1]);
  write({ pid: process.pid, startedAt: new Date(Date.now() - process.uptime() * 1000).toISOString(), port: null });
  const child = spawn(process.execPath, [core], {
    env: { ...process.env, ALWEICE_HUB_PORT: String(port), ALWEICE_HUB_PARENT_PID: String(process.pid) },
    stdio: 'ignore',
    windowsHide: true,
  });
  const exited = new Promise((r) => child.once('exit', r));
  while (!(await answers(port))) await sleep(100);
  write({ port });
  for (;;) {
    await sleep(200);
    if (process.env.FAKE_APP_IGNORE_QUIT === '1' || !existsSync(quitFile)) continue;
    rmSync(quitFile, { force: true });
    await askToStop(port);
    await Promise.race([exited, sleep(5000)]);
    write({ pid: null, port: null });
    process.exit(0);
  }
}
