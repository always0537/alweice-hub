import { DEFAULT_PORT, dataDir } from './config.ts';
import { ensure } from './ensure.ts';
import { selfLaunch, thisRuntime, type Runtime } from './launch.ts';
import { REFUSAL, route } from './route.ts';
import { serviceManager } from './service/index.ts';
import { formatStatus, getStatus, url } from './status.ts';
import { stopCore } from './stop.ts';
import { VERSION } from './version.ts';

export const USAGE = `Alweice Hub ${VERSION}

Usage: alweice-hub <command> [--port <n>]

  status [--json]   Is the core running, and does it start at login
  start             Start the core in the background
  stop              Stop it
  restart           Stop, then start
  autostart on|off  Start it at login, or stop doing so (does not start or stop it now)
  run               Run in the foreground (what the login item runs)
  version           Print the version
`;

/** The desktop app's copy (run under Electron) keeps these commands until the app itself manages the core */
export const DESKTOP_USAGE = `Alweice Hub ${VERSION}

Usage: alweice-hub <command> [--port <n>]

  status [--json]      Is the core running, and does it start at login
  start                Start the core in the background
  stop                 Stop it
  restart              Stop, then start
  install [--if-none]  Start it now and every time you log in
                       (--if-none: keep a login item that is already there)
  uninstall            Stop it and stop starting it at login (keeps your data)
  run                  Run in the foreground (what the login item runs)
  version              Print the version
`;

export type Kind = 'core' | 'desktop';

const COMMANDS: Record<Kind, Set<string>> = {
  core: new Set(['version', 'status', 'start', 'stop', 'restart', 'autostart', 'run']),
  desktop: new Set(['version', 'status', 'start', 'stop', 'restart', 'install', 'uninstall', 'run']),
};

export type Args = { command: string; port: number; json: boolean; ifNone: boolean; autostart?: 'on' | 'off' };

export function parseArgs(argv: string[], kind: Kind = 'core'): Args {
  const help: Args = { command: 'help', port: DEFAULT_PORT, json: false, ifNone: false };
  if (argv.length === 1 && argv[0] === '--help') return help;
  const [command, ...rest] = argv;
  if (command === undefined) return help;
  if (command.startsWith('-') || !COMMANDS[kind].has(command)) throw new Error(`Unknown command ${command}`);
  const args: Args = { command, port: DEFAULT_PORT, json: false, ifNone: false };
  for (let i = 0; i < rest.length; i++) {
    const a = rest[i]!;
    if (a === '--port') {
      const value = rest[++i];
      const port = Number(value);
      if (value === undefined || !/^\d+$/.test(value) || port < 1 || port > 65535) throw new Error('--port needs a number from 1 to 65535');
      args.port = port;
    } else if (a === '--json' && command === 'status') args.json = true;
    else if (a === '--if-none' && command === 'install') args.ifNone = true;
    else if (a.startsWith('-')) throw new Error(`Unknown option ${a} for ${command}`);
    else if (command === 'autostart' && args.autostart === undefined && (a === 'on' || a === 'off')) args.autostart = a;
    else if (command === 'autostart' && args.autostart === undefined) throw new Error('autostart needs on or off');
    else throw new Error(`Unexpected argument ${a}`);
  }
  if (command === 'autostart' && args.autostart === undefined) throw new Error('autostart needs on or off');
  return args;
}

export async function runServer(port: number): Promise<number> {
  const { serve } = await import('./serve.ts');
  const r = await serve(port);
  if (!r.ok) {
    console.error(r.error.code === 'EADDRINUSE' ? `Port ${port} is used by another program.` : r.error.message);
    // The login items never restart the core, so a failure exit can't start a retry loop
    return 1;
  }
  console.log(`Alweice Hub ${VERSION} (pid ${process.pid}): ${url(port)}`);
  return -1;
}

async function start(port: number): Promise<number> {
  const r = await ensure({ port, mode: 'start' });
  (r.ok ? console.log : console.error)(r.message);
  return r.ok ? 0 : 1;
}

async function stop(port: number): Promise<number> {
  const r = await stopCore(port);
  (r.ok ? console.log : console.error)(r.message);
  return r.ok ? 0 : 1;
}

async function restart(port: number): Promise<number> {
  const stopped = await stopCore(port);
  if (!stopped.ok) {
    console.error(stopped.message);
    return 1;
  }
  return start(port);
}

/** Only changes the login item; the core keeps running or stays stopped */
async function autostart(value: 'on' | 'off', port: number): Promise<number> {
  const manager = serviceManager();
  const available = await manager.available();
  if (value === 'on') {
    if (!available) {
      console.error(`This machine can't start the core at login (no ${manager.name}).`);
      return 1;
    }
    await manager.install(selfLaunch(), port);
    console.log(`Starts at login (${manager.name}).`);
    return 0;
  }
  if (available && (await manager.registered()) !== null) {
    await manager.uninstall();
    console.log('No longer starts at login.');
  } else console.log('Not registered.');
  return 0;
}

/** Runs one CLI command; returns the exit code, or -1 while `run` keeps serving */
export async function main(argv: string[], rt: Runtime = thisRuntime()): Promise<number> {
  const kind = route(rt);
  // The npm copy does nothing at all next to the desktop app, not even --help
  if (kind === 'npm-refuse') {
    console.error(REFUSAL);
    return 1;
  }
  const usage = kind === 'desktop' ? DESKTOP_USAGE : USAGE;
  let args: Args;
  try {
    args = parseArgs(argv, kind);
  } catch (e) {
    console.error(`${(e as Error).message}\n`);
    console.error(usage);
    return 1;
  }
  const { command, port } = args;

  switch (command) {
    case 'help':
      console.log(usage);
      return 0;
    case 'version':
      console.log(VERSION);
      return 0;
    case 'run':
      return runServer(port);
    case 'status': {
      const s = await getStatus(port);
      console.log(args.json ? JSON.stringify(s) : formatStatus(s));
      return 0;
    }
    case 'start':
      return start(port);
    case 'stop':
      return stop(port);
    case 'restart':
      return restart(port);
    case 'autostart':
      return autostart(args.autostart!, port);
    case 'install': {
      const r = await ensure({ port, mode: args.ifNone ? 'install-if-none' : 'install' });
      (r.ok ? console.log : console.error)(r.message);
      return r.ok ? 0 : 1;
    }
    case 'uninstall': {
      const manager = serviceManager();
      const available = await manager.available();
      const regPort = available ? await manager.registeredPort() : null;
      // The login item's core may run on another port than --port
      for (const p of new Set([port, ...(regPort === null ? [] : [regPort])])) {
        const stopped = await stopCore(p);
        if (!stopped.ok) {
          console.error(`${stopped.message} The login item stays.`);
          return 1;
        }
      }
      const had = available && (await manager.registered()) !== null;
      if (available) await manager.uninstall();
      console.log(had ? `No longer starts at login. Your data stays in ${dataDir()}` : 'Not registered.');
      return 0;
    }
  }
  return 1;
}
