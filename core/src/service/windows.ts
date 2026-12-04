import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, win32 } from 'node:path';
import { DEFAULT_PORT, serviceName } from '../config.ts';
import { BACKGROUND_FLAG } from '../launch.ts';
import { portArgs, run, runOk, stripTail, tailPort, T, type Launch, type ServiceManager } from './types.ts';

const RUN_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run';
export const valueName = (): string => serviceName() ?? 'AlweiceHub';

/**
 * The npm package: runs `<argv> start` at logon without a console window; start then launches the core in the background.
 * The desktop app: runs `<app exe> --background`, a GUI program that starts the core and exits.
 */
export function runValue(l: Launch, port: number): string {
  const tail = portArgs(port, DEFAULT_PORT);
  const app = l.argv.at(-1) === BACKGROUND_FLAG;
  const conhost = win32.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'conhost.exe');
  const args = app ? [...l.argv, ...tail] : [conhost, '--headless', ...l.argv, 'start', ...tail];
  return args.map((a) => `"${a}"`).join(' ');
}

/** True for the npm package's shape, which starts the core through conhost */
export const viaConsole = (value: string): boolean => win32.basename(splitCommandLine(value)[0] ?? '').toLowerCase() === 'conhost.exe';

/** The desktop app shape as [exe, ...args] to start without a shell; null for anything else, which runs through cmd */
export function appCommand(value: string): string[] | null {
  if (viaConsole(value)) return null;
  const args = splitCommandLine(value);
  const isApp = args[0]?.toLowerCase().endsWith('.exe') && parseRunValue(value).at(-1) === BACKGROUND_FLAG;
  return isApp ? args : null;
}

const unescapeReg = (s: string) => s.replace(/\\(.)/g, '$1');

/** The string data of `name` in a .reg export, or null */
export function regExportValue(text: string, name: string): string | null {
  for (const line of text.split(/\r?\n/)) {
    const m = /^"((?:[^"\\]|\\.)*)"="((?:[^"\\]|\\.)*)"$/.exec(line);
    if (m && unescapeReg(m[1]!).toLowerCase() === name.toLowerCase()) return unescapeReg(m[2]!);
  }
  return null;
}

export function splitCommandLine(line: string): string[] {
  return [...line.matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]!);
}

/** The Run value's arguments, after conhost and --headless when it has them */
function runArgs(value: string): string[] {
  const args = splitCommandLine(value);
  if (!viaConsole(value)) return args;
  args.shift();
  if (args[0] === '--headless') args.shift();
  return args;
}

/** The argv a Run value starts, without conhost, --headless and the trailing `[start] [--port n]` */
export function parseRunValue(value: string): string[] {
  const args = runArgs(value);
  if (viaConsole(value)) return stripTail(args, 'start');
  return args.length >= 2 && args.at(-2) === '--port' ? args.slice(0, -2) : args;
}

export const runValuePort = (value: string): number => tailPort(runArgs(value), DEFAULT_PORT);

/**
 * Measured: `reg query` writes to a pipe in the console's OEM code page (e.g. cp950), so non-ASCII
 * paths come back garbled; `reg export` writes UTF-16 to a file.
 */
export async function readRunValue(): Promise<string | null> {
  const dir = await mkdtemp(join(tmpdir(), 'alweice-hub-reg-'));
  try {
    const file = join(dir, 'run.reg');
    if ((await run('reg', ['export', RUN_KEY, file, '/y'], T)).code !== 0) return null;
    return regExportValue((await readFile(file, 'utf16le')).replace(/^\uFEFF/, ''), valueName());
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

export const windows: ServiceManager = {
  name: 'logon',
  available: async () => true,
  async registered() {
    const value = await readRunValue();
    return value === null ? null : parseRunValue(value);
  },
  async registeredPort() {
    const value = await readRunValue();
    return value === null ? null : runValuePort(value);
  },
  // A Run value can't carry environment variables, so Launch.env is not used
  async install(l, port) {
    await runOk('reg', ['add', RUN_KEY, '/v', valueName(), '/t', 'REG_SZ', '/d', runValue(l, port), '/f'], T);
  },
  async uninstall() {
    if ((await readRunValue()) !== null) await runOk('reg', ['delete', RUN_KEY, '/v', valueName(), '/f'], T);
  },
  start: () => null,
  stop: () => null,
};
