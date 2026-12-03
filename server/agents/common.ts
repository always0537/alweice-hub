import type { HostOps } from '../host/types.ts';
import type { PlanEntry } from '../../src/types.ts';

export async function detectCommand(host: HostOps, command: string, versionArgs = ['--version']) {
  const path = await host.which(command);
  if (!path) return null;
  const version = (await host.run(path, versionArgs, 15000)).split(/\r?\n/)[0]?.trim();
  return { path, version: version || undefined };
}

/** Folders in the home directory matching pattern, the default one first */
export async function homeDirsMatching(host: HostOps, pattern: RegExp, defaultDir: string) {
  const names = await host.listDirs(host.homeDir).catch(() => [] as string[]);
  const dirs = names.filter((n) => pattern.test(n)).map((n) => host.join(host.homeDir, n));
  return dirs.sort((a, b) => (host.samePath(a, defaultDir) ? -1 : host.samePath(b, defaultDir) ? 1 : a.localeCompare(b)));
}

/** Only reports whether the top-level key exists; never returns its value */
export async function jsonHasKey(host: HostOps, file: string, key: string) {
  const text = await host.readText(file);
  if (text === undefined) return false;
  try {
    const data: unknown = JSON.parse(text);
    return typeof data === 'object' && data !== null && key in data;
  } catch {
    return false;
  }
}

export function planStatus(s: string | undefined): PlanEntry['status'] {
  return s === 'completed' || s === 'in_progress' ? s : 'pending';
}

/** The script or program a Windows .cmd wrapper from npm runs, as an absolute path */
export function cmdShimTarget(shimText: string): string | null {
  const targets = [...shimText.matchAll(/"%~?dp0%?\\([^"%]+)"/g)].map((m) => m[1]).filter((p) => !/(^|\\)node\.exe$/i.test(p));
  return targets.at(-1) ?? null;
}

/** Programs that can't start a .cmd wrapper get what it runs instead; null when it isn't an npm wrapper */
export async function unwrapCmdShim(host: HostOps, path: string): Promise<string | null> {
  if (!/\.(cmd|bat)$/i.test(path)) return path;
  const dir = host.parentOf(path);
  const text = await host.readText(path);
  const rel = text === undefined ? null : cmdShimTarget(text);
  if (!dir || !rel) return null;
  const target = host.join(dir, rel);
  return (await host.isFile(target)) ? target : null;
}
