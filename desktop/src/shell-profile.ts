import { lstat, mkdir, readFile, symlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';

export const PATH_LINE = 'export PATH="$HOME/.local/bin:$PATH" # added by Alweice Hub';

/** The profile with PATH_LINE added, or null when it already has the line; null content means the file does not exist */
export function withPathLine(content: string | null): string | null {
  const text = content ?? '';
  if (text.split(/\r?\n/).includes(PATH_LINE)) return null;
  const sep = text === '' || text.endsWith('\n') ? '' : '\n';
  return `${text}${sep}${PATH_LINE}\n`;
}

async function readOrNull(file: string): Promise<string | null> {
  try {
    return await readFile(file, 'utf8');
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === 'ENOENT') return null;
    throw e;
  }
}

async function exists(file: string): Promise<boolean> {
  try {
    await lstat(file);
    return true;
  } catch {
    return false;
  }
}

/**
 * Puts the alweice-hub command on PATH for new terminals (macOS): links ~/.local/bin/alweice-hub to the
 * launcher unless something is already there, and adds PATH_LINE to ~/.zprofile and an existing ~/.bash_profile
 */
export async function addToPath(launcher: string, home: string): Promise<void> {
  const bin = join(home, '.local', 'bin');
  const link = join(bin, 'alweice-hub');
  if (!(await exists(link))) {
    await mkdir(bin, { recursive: true });
    await symlink(launcher, link);
  }
  const profiles = [join(home, '.zprofile')];
  if (await exists(join(home, '.bash_profile'))) profiles.push(join(home, '.bash_profile'));
  for (const file of profiles) {
    const next = withPathLine(await readOrNull(file));
    if (next !== null) await writeFile(file, next);
  }
}
