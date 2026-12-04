import { existsSync, statSync } from 'node:fs';
import { readFile, realpath } from 'node:fs/promises';
import { isAbsolute, join, relative, resolve } from 'node:path';
import { plistPath, programArguments } from './service/launchd.ts';
import { run } from './service/types.ts';

const SHELL_MS = 5000;

const names = (platform: NodeJS.Platform) => (platform === 'win32' ? ['alweice-hub.cmd', 'alweice-hub.exe', 'alweice-hub'] : ['alweice-hub']);

/** PATH entries on Windows may be quoted; join() takes care of a trailing separator */
const cleanDir = (dir: string) => dir.trim().replace(/^"(.*)"$/, '$1');

function inside(child: string, parent: string, platform: NodeJS.Platform): boolean {
  const fold = (s: string) => (platform === 'win32' ? s.toLowerCase() : s);
  const rel = relative(fold(parent), fold(child));
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
}

async function real(path: string): Promise<string | null> {
  try {
    return await realpath(path);
  } catch {
    return null;
  }
}

/**
 * The first alweice-hub on these directories that is not the desktop app's own.
 * Paths are resolved first: the desktop app puts a link in ~/.local/bin that points into its app bundle,
 * which is in exclude.
 */
export async function findOnPath(dirs: string[], exclude: string[], platform: NodeJS.Platform = process.platform): Promise<string | null> {
  const excluded = await Promise.all(exclude.map(async (e) => (await real(e)) ?? resolve(e)));
  for (const raw of dirs) {
    const dir = cleanDir(raw);
    if (!dir) continue;
    for (const name of names(platform)) {
      const candidate = join(dir, name);
      try {
        if (!statSync(candidate).isFile()) continue;
      } catch {
        continue;
      }
      const target = await real(candidate);
      if (target === null) continue;
      if (excluded.some((e) => inside(target, e, platform))) continue;
      return candidate;
    }
  }
  return null;
}

/** The last line: a login profile may print its own lines first */
export const pathFromShell = (stdout: string): string[] => (stdout.trim().split(/\r?\n/).at(-1) ?? '').split(':').filter(Boolean);

/** macOS: the PATH of a login shell, which has nvm and the like that a GUI app's own PATH lacks */
export async function loginShellPath(): Promise<string[]> {
  const r = await run('/bin/zsh', ['-lc', 'print -r -- $PATH'], { timeoutMs: SHELL_MS });
  return r.code === 0 ? pathFromShell(r.stdout) : [];
}

/**
 * Whether the package an npm login item plist starts is still there. Checks the second argument
 * (bin/alweice-hub.js), not the first: after `npm uninstall` alone, node is still there but the package is not.
 */
export function loginItemAlive(plistText: string): boolean {
  const script = programArguments(plistText)?.[1];
  return script !== undefined && isAbsolute(script) && existsSync(script);
}

/** macOS: the npm package's login item exists and the package it starts is still installed */
export async function npmLoginItemAlive(): Promise<boolean> {
  let text: string;
  try {
    text = await readFile(plistPath(), 'utf8');
  } catch {
    return false;
  }
  return loginItemAlive(text);
}

/** Whether this machine has the npm package: on the PATH, or (macOS) behind its login item */
export async function npmCopyPresent(
  { pathDirs, exclude }: { pathDirs: string[]; exclude: string[] },
  platform: NodeJS.Platform = process.platform,
): Promise<boolean> {
  if ((await findOnPath(pathDirs, exclude, platform)) !== null) return true;
  return platform === 'darwin' && (await npmLoginItemAlive());
}
