// alweice-hub: runs the Hub and registers it to start at login
import { spawn } from 'node:child_process';
import { mkdirSync, openSync } from 'node:fs';
import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { DEFAULT_HOST, DEFAULT_PORT, HUB_DIR, LOG_FILE, STOP_HEADER } from './config.ts';
import { lingering, serviceManager, type Launch } from './service/index.ts';
import { run } from './service/types.ts';
import { VERSION } from './version.ts';

const USAGE = `Alweice Agent Hub ${VERSION}

Usage: alweice-hub <command> [--port <n>]

  status [--json]  Is the Hub running, and does it start at login
  start            Start the Hub in the background
  stop             Stop it
  restart          Stop, then start
  open             Start it if needed and open it in the browser
  install          Start it now and every time you log in
  uninstall        Stop it and stop starting it at login (keeps your data)
  run              Run in the foreground (what the login service runs)
  version          Print the version
`;

export type Probe = { state: 'running'; version: string; pid: number } | { state: 'stopped' } | { state: 'foreign' };

export function parseArgs(argv: string[]): { command: string; port: number; json: boolean } {
  let command = 'help';
  let port = DEFAULT_PORT;
  let json = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--port') {
      port = Number(argv[++i]);
      if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('--port needs a number from 1 to 65535');
    } else if (a === '--json') json = true;
    else if (a.startsWith('-')) throw new Error(`Unknown option ${a}`);
    else if (command === 'help') command = a;
    else throw new Error(`Unexpected argument ${a}`);
  }
  return { command, port, json };
}

export async function probe(port: number): Promise<Probe> {
  try {
    const r = await fetch(`http://${DEFAULT_HOST}:${port}/api/hub`, { signal: AbortSignal.timeout(2000) });
    const body = r.ok ? ((await r.json()) as { version?: unknown; pid?: unknown }) : null;
    if (typeof body?.version === 'string' && typeof body.pid === 'number') return { state: 'running', version: body.version, pid: body.pid };
    return { state: 'foreign' };
  } catch (e) {
    return (e as { cause?: { code?: string } }).cause?.code === 'ECONNREFUSED' ? { state: 'stopped' } : { state: 'foreign' };
  }
}

async function waitFor(port: number, state: Probe['state'], ms = 15000): Promise<Probe> {
  const until = Date.now() + ms;
  for (;;) {
    const p = await probe(port);
    if (p.state === state || Date.now() > until) return p;
    await new Promise((r) => setTimeout(r, 250));
  }
}

/** PowerShell that runs argv through Win32_Process.Create with its output appended to log, and fails when WMI refuses */
export function wmiCreate(argv: string[], log: string): string {
  const line = `cmd.exe /d /c "${argv.map((a) => `"${a}"`).join(' ')} >> "${log}" 2>&1"`;
  const cmd = line.replace(/'/g, "''");
  return [
    `$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = '${cmd}' }`,
    `if ($r.ReturnValue -ne 0) { [Console]::Error.WriteLine('Win32_Process.Create returned ' + $r.ReturnValue); exit 1 }`,
  ].join('\n');
}

const CLI = fileURLToPath(import.meta.url);
const url = (port: number) => `http://${DEFAULT_HOST}:${port}`;

export async function main(argv: string[]): Promise<number> {
  const { command, port, json } = parseArgs(argv);
  const launch: Launch = {
    node: process.execPath,
    cli: CLI,
    args: port === DEFAULT_PORT ? [] : ['--port', String(port)],
    path: process.env.PATH ?? '',
  };
  const manager = serviceManager();
  const managed = async () => (await manager.available()) && (await manager.installed());

  async function start(): Promise<number> {
    const now = await probe(port);
    if (now.state === 'running') return console.log(`Already running: ${url(port)}`), 0;
    if (now.state === 'foreign') return console.error(`Port ${port} is used by another program.`), 1;
    const byManager = (await managed()) ? manager.start() : null;
    if (byManager) await byManager;
    else if (process.platform === 'win32' && process.env.SSH_CONNECTION) {
      // Windows' sshd ends everything a session started when it closes; WMI starts it outside the session
      mkdirSync(dirname(LOG_FILE), { recursive: true });
      const r = await run('powershell', ['-NoProfile', '-NonInteractive', '-Command', wmiCreate([launch.node, CLI, 'run', ...launch.args], LOG_FILE)]);
      if (r.code !== 0) return console.error(`Could not start the Hub outside the SSH session: ${(r.stderr || r.stdout).trim()}`), 1;
    } else {
      mkdirSync(dirname(LOG_FILE), { recursive: true });
      const log = openSync(LOG_FILE, 'a');
      spawn(launch.node, [CLI, 'run', ...launch.args], { detached: true, windowsHide: true, stdio: ['ignore', log, log] }).unref();
    }
    const p = await waitFor(port, 'running');
    if (p.state !== 'running') return console.error(`The Hub did not start. See ${LOG_FILE}`), 1;
    console.log(`Running: ${url(port)}`);
    return 0;
  }

  async function stop(): Promise<number> {
    if ((await probe(port)).state !== 'running') return console.log('Not running.'), 0;
    const byManager = (await managed()) ? manager.stop() : null;
    if (byManager) await byManager;
    if ((await waitFor(port, 'stopped', byManager ? 10000 : 0)).state !== 'stopped') {
      await fetch(`${url(port)}/api/hub/stop`, { method: 'POST', headers: { [STOP_HEADER]: '1' } }).catch(() => {});
    }
    if ((await waitFor(port, 'stopped')).state !== 'stopped') return console.error('The Hub did not stop.'), 1;
    console.log('Stopped.');
    return 0;
  }

  async function status(): Promise<number> {
    const p = await probe(port);
    const available = await manager.available();
    const autostart = available ? await manager.installed() : null;
    const linger = process.platform === 'linux' && autostart ? await lingering() : null;
    if (json) {
      console.log(JSON.stringify({ version: VERSION, port, ...p, manager: manager.name, autostart, linger, dataDir: HUB_DIR, log: LOG_FILE }));
      return 0;
    }
    console.log(`Alweice Agent Hub ${VERSION}`);
    if (p.state === 'running') {
      console.log(`Running:   yes, pid ${p.pid}, ${url(port)}`);
      if (p.version !== VERSION) console.log(`           it is version ${p.version}; run alweice-hub restart to use ${VERSION}`);
    } else console.log(`Running:   ${p.state === 'stopped' ? 'no' : `no, port ${port} is used by another program`}`);
    console.log(`At login:  ${autostart === null ? `unavailable (no ${manager.name})` : autostart ? `yes (${manager.name})` : 'no'}`);
    if (linger === false) console.log('           Stops when you log out. To keep it running: loginctl enable-linger');
    console.log(`Data:      ${HUB_DIR}`);
    console.log(`Log:       ${LOG_FILE}`);
    return 0;
  }

  switch (command) {
    case 'help':
      return console.log(USAGE), 0;
    case 'version':
      return console.log(VERSION), 0;
    case 'run': {
      const { startHub } = await import('./hub.ts');
      await startHub({ port });
      console.log(`Alweice Agent Hub ${VERSION}: ${url(port)}`);
      console.log(`PATH: ${process.env.PATH ?? ''}`);
      return -1;
    }
    case 'start':
      return start();
    case 'stop':
      return stop();
    case 'restart': {
      const code = await stop();
      return code || start();
    }
    case 'status':
      return status();
    case 'open': {
      const code = await start();
      if (code) return code;
      const [cmd, ...args] =
        process.platform === 'win32' ? ['explorer.exe', url(port)] : process.platform === 'darwin' ? ['open', url(port)] : ['xdg-open', url(port)];
      await run(cmd, args);
      return 0;
    }
    case 'install': {
      if (!(await manager.available())) {
        console.warn(`This machine has no ${manager.name} user instance, so the Hub won't start at login. Starting it now.`);
        return start();
      }
      const code = await stop();
      if (code) return code;
      await manager.install(launch);
      console.log(`Starts at login (${manager.name}).`);
      return start();
    }
    case 'uninstall': {
      const code = await stop();
      if (code) return code;
      if (await manager.available()) await manager.uninstall();
      console.log(`No longer starts at login. Your data stays in ${HUB_DIR}`);
      return 0;
    }
    default:
      console.error(`Unknown command ${command}\n`);
      console.log(USAGE);
      return 1;
  }
}

if (import.meta.main) {
  main(process.argv.slice(2)).then(
    (code) => code >= 0 && process.exit(code),
    (e: Error) => {
      console.error(e.message);
      process.exit(1);
    },
  );
}
