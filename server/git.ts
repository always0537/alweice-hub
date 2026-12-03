// Reads git's own files (no git process): the branch, and which checkouts (main and linked worktrees) share a repository.
import type { HostOps } from './host/types.ts';

interface Checkout {
  root: string;
  gitDir: string;
  /** Folder names from root down to the directory asked about */
  sub: string[];
}

const baseName = (host: HostOps, p: string) => p.slice((host.parentOf(p) ?? '').length).replace(/^[\\/]+/, '');
const isAbsolute = (p: string) => /^([a-zA-Z]:)?[\\/]/.test(p);

async function findCheckout(host: HostOps, dir: string): Promise<Checkout | null> {
  const sub: string[] = [];
  for (let d: string | null = dir; d; d = host.parentOf(d)) {
    const dotGit = host.join(d, '.git');
    let gitDir: string | undefined;
    if (await host.isDir(dotGit)) gitDir = dotGit;
    else if (await host.isFile(dotGit)) {
      // Worktrees and submodules: .git is a file pointing at the real git dir
      const target = (await host.readText(dotGit))?.match(/^gitdir:\s*(.+)$/m)?.[1].trim();
      if (target) gitDir = isAbsolute(target) ? target : host.join(d, target);
    }
    if (gitDir) return { root: d, gitDir, sub: sub.reverse() };
    sub.push(baseName(host, d));
  }
  return null;
}

async function readBranch(host: HostOps, gitDir: string) {
  const head = (await host.readText(host.join(gitDir, 'HEAD')))?.trim();
  if (!head) return null;
  return head.match(/^ref:\s*refs\/heads\/(.+)$/)?.[1] ?? head.slice(0, 7);
}

/** A linked worktree's git dir has a commondir file leading to the main checkout's .git */
async function mainRoot(host: HostOps, c: Checkout): Promise<string | null> {
  const common = (await host.readText(host.join(c.gitDir, 'commondir')))?.trim();
  if (!common) return c.root;
  return host.parentOf(host.resolvePath(isAbsolute(common) ? common : host.join(c.gitDir, common)));
}

const inside = (host: HostOps, root: string, sub: string[]) => (sub.length ? host.join(root, ...sub) : root);

export interface GitInfo {
  branch: string | null;
  /** Folder name of the linked worktree dir is in; null in the main checkout or outside git */
  worktree: string | null;
  /** The same folder in the main checkout, when dir is in a linked worktree */
  mainCwd: string | null;
}

export async function gitInfo(host: HostOps, dir: string): Promise<GitInfo> {
  const c = await findCheckout(host, dir);
  if (!c) return { branch: null, worktree: null, mainCwd: null };
  const branch = await readBranch(host, c.gitDir);
  const main = await mainRoot(host, c);
  if (!main || host.samePath(main, c.root)) return { branch, worktree: null, mainCwd: null };
  return { branch, worktree: baseName(host, c.root), mainCwd: inside(host, main, c.sub) };
}

/** Current branch of the repository containing dir; a short hash when detached */
export async function gitBranch(host: HostOps, dir: string): Promise<string | null> {
  return (await gitInfo(host, dir)).branch;
}

/** The same folder in the repository's other checkouts, as git lists them in .git/worktrees (removed ones are gone from there) */
export async function otherCheckouts(host: HostOps, dir: string): Promise<{ dir: string; worktree: string | null }[]> {
  const c = await findCheckout(host, dir);
  if (!c) return [];
  const main = await mainRoot(host, c);
  if (!main) return [];
  const roots: { root: string; worktree: string | null }[] = [{ root: main, worktree: null }];
  const listDir = host.join(main, '.git', 'worktrees');
  const names = (await host.isDir(listDir)) ? await host.listDirs(listDir).catch(() => []) : [];
  for (const name of names) {
    const pointer = (await host.readText(host.join(listDir, name, 'gitdir')))?.trim();
    const root = pointer && host.parentOf(host.resolvePath(pointer));
    if (root) roots.push({ root, worktree: baseName(host, root) });
  }
  return roots.filter((r) => !host.samePath(r.root, c.root)).map((r) => ({ dir: inside(host, r.root, c.sub), worktree: r.worktree }));
}
