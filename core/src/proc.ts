import { readFile } from 'node:fs/promises';
import { run } from './service/types.ts';

export const QUERY_MS = 5000;
/** How far the OS's start time may be from the one the process recorded */
const MATCH_MS = 10000;

export function alive(pid: number): boolean {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    // EPERM: it exists but belongs to someone else
    return (e as NodeJS.ErrnoException).code === 'EPERM';
  }
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** `ps -o pid=,lstart=` lines under LC_ALL=C, e.g. ` 123 Thu Dec  4 16:00:00 2026`, in local time */
export function parsePsLstart(text: string): Map<number, Date> {
  const out = new Map<number, Date>();
  for (const line of text.split(/\r?\n/)) {
    const m = /^\s*(\d+)\s+\w{3}\s+(\w{3})\s+(\d{1,2})\s+(\d{1,2}):(\d{2}):(\d{2})\s+(\d{4})\s*$/.exec(line);
    if (!m) continue;
    const month = MONTHS.indexOf(m[2]!);
    if (month < 0) continue;
    out.set(Number(m[1]), new Date(Number(m[7]), month, Number(m[3]), Number(m[4]), Number(m[5]), Number(m[6])));
  }
  return out;
}

/** `<pid>\t<ISO 8601>` lines from PowerShell */
export function parsePidTimes(text: string): Map<number, Date> {
  const out = new Map<number, Date>();
  for (const line of text.split(/\r?\n/)) {
    const m = /^(\d+)\t(\S+)$/.exec(line.trim());
    if (!m) continue;
    const t = Date.parse(m[2]!);
    if (!Number.isNaN(t)) out.set(Number(m[1]), new Date(t));
  }
  return out;
}

/** Field 22 (starttime, in clock ticks since boot) of /proc/<pid>/stat */
export function statStartTicks(stat: string): number | null {
  // Field 2 is the program name in parentheses and may itself contain spaces and ')'
  const rest = stat.slice(stat.lastIndexOf(')') + 1).trim().split(/\s+/);
  // rest[0] is field 3
  const v = Number(rest[22 - 3]);
  return Number.isFinite(v) ? v : null;
}

async function windowsTimes(pids: number[], timeoutMs: number): Promise<Map<number, Date>> {
  const filter = pids.map((p) => `ProcessId=${p}`).join(' OR ');
  const script = `Get-CimInstance Win32_Process -Filter '${filter}' | ForEach-Object { "$($_.ProcessId)\`t$($_.CreationDate.ToUniversalTime().ToString('o'))" }`;
  const r = await run('powershell', ['-NoProfile', '-NonInteractive', '-Command', script], { timeoutMs });
  // Keeps the lines for the pids it could read even when it fails on another
  return parsePidTimes(r.stdout);
}

async function macTimes(pids: number[], timeoutMs: number): Promise<Map<number, Date>> {
  const r = await run('ps', ['-o', 'pid=,lstart=', '-p', pids.join(',')], { timeoutMs, env: { LC_ALL: 'C' } });
  // ps exits 1 when one of the pids is gone but still prints the others
  return parsePsLstart(r.stdout);
}

async function linuxTimes(pids: number[], timeoutMs: number): Promise<Map<number, Date>> {
  const out = new Map<number, Date>();
  let btime: number;
  try {
    const m = /^btime\s+(\d+)$/m.exec(await readFile('/proc/stat', 'utf8'));
    if (!m) return out;
    btime = Number(m[1]);
  } catch {
    return out;
  }
  const r = await run('getconf', ['CLK_TCK'], { timeoutMs });
  const hz = Number(r.stdout.trim());
  if (r.code !== 0 || !(hz > 0)) return out;
  for (const pid of pids) {
    try {
      const ticks = statStartTicks(await readFile(`/proc/${pid}/stat`, 'utf8'));
      if (ticks !== null) out.set(pid, new Date((btime + ticks / hz) * 1000));
    } catch {
      // Gone
    }
  }
  return out;
}

/** When the OS says each process started; null for pids it does not know. One external command for all pids. */
export async function startTimes(pids: number[], timeoutMs: number = QUERY_MS, platform: NodeJS.Platform = process.platform): Promise<Map<number, Date | null>> {
  // Only integers ever reach a command line
  const valid = [...new Set(pids.filter((p) => Number.isInteger(p) && p > 0))];
  const result = new Map<number, Date | null>(pids.map((p) => [p, null]));
  if (valid.length === 0) return result;
  const found =
    platform === 'win32' ? await windowsTimes(valid, timeoutMs) : platform === 'darwin' ? await macTimes(valid, timeoutMs) : await linuxTimes(valid, timeoutMs);
  for (const [pid, t] of found) if (result.has(pid)) result.set(pid, t);
  return result;
}

/** The process is alive and the OS started it within 10 seconds of startedAt */
export async function verify(pid: number, startedAt: string, times?: Map<number, Date | null>, timeoutMs: number = QUERY_MS): Promise<boolean> {
  const recorded = Date.parse(startedAt);
  if (!alive(pid) || Number.isNaN(recorded)) return false;
  const t = (times ?? (await startTimes([pid], timeoutMs))).get(pid);
  return t != null && Math.abs(t.getTime() - recorded) <= MATCH_MS;
}

/** Ends this one process at once: TerminateProcess on Windows, SIGKILL elsewhere */
export function kill(pid: number): void {
  if (!Number.isInteger(pid) || pid <= 0) return;
  try {
    if (process.platform === 'win32') process.kill(pid);
    else process.kill(pid, 'SIGKILL');
  } catch {
    // Already gone
  }
}
