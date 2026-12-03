// Talking to another machine over the system's OpenSSH client.
// The SSH target is the only user input that reaches a command line; it is checked here first.
// Everything run on the other machine is a fixed script.
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { UserError } from '../errors.ts';

/** port null: whatever ssh_config says, else 22 */
export type SshTarget = { target: string; port: number | null };

const TARGET = /^(?:[A-Za-z0-9._-]+@)?[A-Za-z0-9._-]+$/;

/** user@host or a ~/.ssh/config alias; never starts with "-", so ssh can't read it as an option */
export function parseTarget(target: unknown, port?: unknown): SshTarget {
  const t = typeof target === 'string' ? target.trim() : '';
  if (!TARGET.test(t) || t.startsWith('-') || t.includes('@-') || t.length > 255) throw new UserError(400, 'error.badSshTarget');
  if (port === undefined || port === null || port === '') return { target: t, port: null };
  const p = Number(port);
  if (!Number.isInteger(p) || p < 1 || p > 65535) throw new UserError(400, 'error.badSshPort');
  return { target: t, port: p };
}

function client(name: 'ssh'): string {
  // Windows' own OpenSSH, not whichever one another tool put first on PATH
  if (process.platform === 'win32') {
    const own = join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'OpenSSH', `${name}.exe`);
    if (existsSync(own)) return own;
  }
  return name;
}

/** Key login only (never a password prompt); a new host's key is trusted the first time */
export function baseOptions(): string[] {
  const opts = ['-o', 'BatchMode=yes', '-o', 'ConnectTimeout=10', '-o', 'StrictHostKeyChecking=accept-new', '-o', 'ServerAliveInterval=15'];
  // For tests and unusual setups: an ssh_config file chosen by whoever starts the Hub
  if (process.env.HUB_SSH_CONFIG) opts.unshift('-F', process.env.HUB_SSH_CONFIG);
  return opts;
}

export type SshResult = { code: number; stdout: string; stderr: string; timedOut: boolean };

function exec(file: string, args: string[], stdin: string | Buffer | undefined, timeoutMs: number): Promise<SshResult> {
  return new Promise((resolve) => {
    const child = spawn(file, args, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
    let stdout = '';
    let stderr = '';
    child.stdout.setEncoding('utf8').on('data', (d: string) => (stdout += d));
    child.stderr.setEncoding('utf8').on('data', (d: string) => (stderr = (stderr + d).slice(-4000)));
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill();
    }, timeoutMs);
    child.on('error', (e) => {
      clearTimeout(timer);
      resolve({ code: -1, stdout, stderr: e.message, timedOut });
    });
    child.on('close', (code) => {
      clearTimeout(timer);
      resolve({ code: code ?? -1, stdout, stderr, timedOut });
    });
    child.stdin.on('error', () => {});
    child.stdin.end(stdin);
  });
}

/** Runs a fixed command on the other machine, with an optional script on stdin */
export function sshRun(t: SshTarget, command: string, stdin?: string, timeoutMs = 60000): Promise<SshResult> {
  return exec(client('ssh'), [...baseOptions(), ...(t.port ? ['-p', String(t.port)] : []), '--', t.target, command], stdin, timeoutMs);
}

/** A failed ssh as a message the UI can show; only exit code 255 is ssh itself failing */
export function sshError(r: SshResult): UserError {
  if (r.timedOut) return new UserError(504, 'error.sshTimeout');
  const detail = r.stderr.trim().split(/\r?\n/).slice(-3).join('\n');
  if (r.code === 255 && /Permission denied|publickey/i.test(r.stderr)) return new UserError(502, 'error.sshAuth', { detail });
  if (r.code === 255 && /Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED/i.test(r.stderr)) return new UserError(502, 'error.sshHostKey', { detail });
  if (r.code === 255 || r.code === -1) return new UserError(502, 'error.sshUnreachable', { detail });
  return new UserError(502, 'error.sshFailed', { detail });
}
