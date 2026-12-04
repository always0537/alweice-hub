import { execFile } from 'node:child_process';
import { spawnEnv } from '../spawn-env.ts';

/** argv starts the core's CLI; env and path go into the login item where the platform allows it */
export type Launch = { argv: string[]; env: Record<string, string>; path: string };

/** Starts the core when the user logs in */
export interface ServiceManager {
  readonly name: string;
  /** False when this machine has no usable service manager (e.g. no systemd user instance) */
  available(): Promise<boolean>;
  /** The argv the login item starts (without the trailing command and --port), or null when there is none */
  registered(): Promise<string[] | null>;
  /** The port the login item starts the core on, or null when there is none */
  registeredPort(): Promise<number | null>;
  /** Registers only; does not start anything */
  install(launch: Launch, port: number): Promise<void>;
  uninstall(): Promise<void>;
  /** Starts the registered core; null: this manager does not own the process */
  start(): Promise<void> | null;
  /** Null or a failure: the caller stops the core over HTTP */
  stop(): Promise<void> | null;
}

export const portArgs = (port: number, defaultPort: number): string[] => (port === defaultPort ? [] : ['--port', String(port)]);

/** Drops a trailing `<command> [--port n]` */
export function stripTail(args: string[], command: string): string[] {
  const out = [...args];
  if (out.length >= 2 && out[out.length - 2] === '--port') out.splice(-2);
  if (out[out.length - 1] === command) out.pop();
  return out;
}

/** The port of a trailing `--port n`, or defaultPort */
export function tailPort(args: string[], defaultPort: number): number {
  return args.length >= 2 && args[args.length - 2] === '--port' ? Number(args[args.length - 1]) : defaultPort;
}

export function run(cmd: string, args: string[]): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve) =>
    execFile(cmd, args, { windowsHide: true, env: spawnEnv() }, (err, stdout, stderr) => {
      const code = err ? (typeof err.code === 'number' ? err.code : 1) : 0;
      resolve({ code, stdout: String(stdout), stderr: String(stderr || (err && typeof err.code !== 'number' ? err.message : '')) });
    }),
  );
}

export async function runOk(cmd: string, args: string[]): Promise<string> {
  const r = await run(cmd, args);
  if (r.code !== 0) throw new Error(`${cmd} ${args.join(' ')} failed: ${(r.stderr || r.stdout).trim()}`);
  return r.stdout;
}
