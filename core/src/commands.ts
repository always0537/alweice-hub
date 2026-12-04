import { DEFAULT_PORT, dataDir } from './config.ts';
import { ensure } from './ensure.ts';
import { serviceManager } from './service/index.ts';
import { formatStatus, getStatus, url } from './status.ts';
import { stopCore } from './stop.ts';
import { VERSION } from './version.ts';

export const USAGE = `Alweice Hub ${VERSION}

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

const COMMANDS = new Set(['version', 'status', 'start', 'stop', 'restart', 'install', 'uninstall', 'run']);

export type Args = { command: string; port: number; json: boolean; ifNone: boolean };

export function parseArgs(argv: string[]): Args {
  if (argv.length === 1 && argv[0] === '--help') return { command: 'help', port: DEFAULT_PORT, json: false, ifNone: false };
  const [command, ...rest] = argv;
  if (command === undefined) return { command: 'help', port: DEFAULT_PORT, json: false, ifNone: false };
  if (command.startsWith('-') || !COMMANDS.has(command)) throw new Error(`Unknown command ${command}`);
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
    else throw new Error(`Unexpected argument ${a}`);
  }
  return args;
}

async function runServer(port: number): Promise<number> {
  const { startServer } = await import('./server.ts');
  let server: Awaited<ReturnType<typeof startServer>>;
  try {
    server = await startServer({ port, onStop: () => process.exit(0) });
  } catch (e) {
    const code = (e as NodeJS.ErrnoException).code;
    console.error(code === 'EADDRINUSE' ? `Port ${port} is used by another program.` : (e as Error).message);
    // Exit 0: systemd (Restart=on-failure) and launchd (KeepAlive.SuccessfulExit=false) would otherwise
    // retry every few seconds for the whole session, and retrying can't free the port
    return 0;
  }
  for (const signal of ['SIGINT', 'SIGTERM'] as const) {
    process.once(signal, () => void server.close().then(() => process.exit(0)));
  }
  console.log(`Alweice Hub ${VERSION} (pid ${process.pid}): ${url(port)}`);
  return -1;
}

/** Runs one CLI command; returns the exit code, or -1 while `run` keeps serving */
export async function main(argv: string[]): Promise<number> {
  let args: Args;
  try {
    args = parseArgs(argv);
  } catch (e) {
    console.error(`${(e as Error).message}\n`);
    console.error(USAGE);
    return 1;
  }
  const { command, port } = args;

  switch (command) {
    case 'help':
      console.log(USAGE);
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
    case 'install': {
      const r = await ensure({ port, mode: command === 'start' ? 'start' : args.ifNone ? 'install-if-none' : 'install' });
      if (r.ok) console.log(r.message);
      else console.error(r.message);
      return r.ok ? 0 : 1;
    }
    case 'stop': {
      const r = await stopCore(port);
      (r.ok ? console.log : console.error)(r.message);
      return r.ok ? 0 : 1;
    }
    case 'restart': {
      const stopped = await stopCore(port);
      if (!stopped.ok) {
        console.error(stopped.message);
        return 1;
      }
      const r = await ensure({ port, mode: 'start' });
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
