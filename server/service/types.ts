import { execFile } from 'node:child_process';

/** node, the CLI script, options after the command (e.g. --port), and the PATH agents are found on */
export type Launch = { node: string; cli: string; args: string[]; path: string };

/** Starts the Hub when the user logs in */
export interface ServiceManager {
  readonly name: string;
  /** False when this machine has no usable service manager (e.g. no systemd user instance) */
  available(): Promise<boolean>;
  installed(): Promise<boolean>;
  /** Registers and starts it */
  install(launch: Launch): Promise<void>;
  /** Stops it and removes the registration */
  uninstall(): Promise<void>;
  /** Null: the manager does not own the process, so the caller starts or stops it itself */
  start(): Promise<void> | null;
  stop(): Promise<void> | null;
}

export function run(cmd: string, args: string[]): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve) =>
    execFile(cmd, args, { windowsHide: true }, (err, stdout, stderr) => {
      const code = err ? (typeof err.code === 'number' ? err.code : 1) : 0;
      resolve({ code, stdout: String(stdout), stderr: String(stderr || (err && typeof err.code !== 'number' ? err.message : '')) });
    }),
  );
}

export async function runOk(cmd: string, args: string[]) {
  const r = await run(cmd, args);
  if (r.code !== 0) throw new Error(`${cmd} ${args.join(' ')} failed: ${(r.stderr || r.stdout).trim()}`);
  return r.stdout;
}
