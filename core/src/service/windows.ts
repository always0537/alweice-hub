import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, win32 } from 'node:path';
import { DEFAULT_PORT, serviceName } from '../config.ts';
import { portArgs, run, runOk, stripTail, tailPort, type Launch, type ServiceManager } from './types.ts';

const RUN_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run';
export const valueName = (): string => serviceName() ?? 'AlweiceHub';

/** Runs `<argv> start` at logon without a console window; start then launches the core in the background */
export function runValue(l: Launch, port: number): string {
  const conhost = win32.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'conhost.exe');
  return [conhost, '--headless', ...l.argv, 'start', ...portArgs(port, DEFAULT_PORT)].map((a) => `"${a}"`).join(' ');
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

/** The Run value's arguments after conhost and --headless */
function runArgs(value: string): string[] {
  const args = splitCommandLine(value).slice(1);
  if (args[0] === '--headless') args.shift();
  return args;
}

/** The argv a Run value starts, without conhost, --headless and the trailing `start [--port n]` */
export function parseRunValue(value: string): string[] {
  return stripTail(runArgs(value), 'start');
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
    if ((await run('reg', ['export', RUN_KEY, file, '/y'])).code !== 0) return null;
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
    await runOk('reg', ['add', RUN_KEY, '/v', valueName(), '/t', 'REG_SZ', '/d', runValue(l, port), '/f']);
  },
  async uninstall() {
    if ((await readRunValue()) !== null) await runOk('reg', ['delete', RUN_KEY, '/v', valueName(), '/f']);
  },
  start: () => null,
  stop: () => null,
};
