import { win32 } from 'node:path';
import { DEFAULT_PORT, serviceName } from '../config.ts';
import { portArgs, run, runOk, stripTail, type Launch, type ServiceManager } from './types.ts';

const RUN_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run';
export const valueName = (): string => serviceName() ?? 'AlweiceHub';

/** Runs `<argv> start` at logon without a console window; start then launches the core in the background */
export function runValue(l: Launch, port: number): string {
  const conhost = win32.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'conhost.exe');
  return [conhost, '--headless', ...l.argv, 'start', ...portArgs(port, DEFAULT_PORT)].map((a) => `"${a}"`).join(' ');
}

/** The data of `name` in `reg query` output: everything after REG_SZ (it may contain spaces) */
export function regData(stdout: string, name: string): string | null {
  for (const line of stdout.split(/\r?\n/)) {
    const m = /^\s+(.+?)\s{4}REG_(?:EXPAND_)?SZ\s{4}(.*)$/.exec(line);
    if (m && m[1]!.toLowerCase() === name.toLowerCase()) return m[2]!;
  }
  return null;
}

export function splitCommandLine(line: string): string[] {
  return [...line.matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]!);
}

/** The argv a Run value starts, without conhost, --headless and the trailing `start [--port n]` */
export function parseRunValue(value: string): string[] {
  const args = splitCommandLine(value).slice(1);
  if (args[0] === '--headless') args.shift();
  return stripTail(args, 'start');
}

export async function readRunValue(): Promise<string | null> {
  const r = await run('reg', ['query', RUN_KEY, '/v', valueName()]);
  return r.code === 0 ? regData(r.stdout, valueName()) : null;
}

export const windows: ServiceManager = {
  name: 'logon',
  available: async () => true,
  async registered() {
    const value = await readRunValue();
    return value === null ? null : parseRunValue(value);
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
