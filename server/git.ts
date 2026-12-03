import type { HostOps } from './host/types.ts';

/** Current branch of the repository containing dir, read from .git/HEAD; a short hash when detached */
export async function gitBranch(host: HostOps, dir: string): Promise<string | null> {
  for (let d: string | null = dir; d; d = host.parentOf(d)) {
    const dotGit = host.join(d, '.git');
    let gitDir: string | undefined;
    if (await host.isDir(dotGit)) gitDir = dotGit;
    else if (await host.isFile(dotGit)) {
      // Worktrees and submodules: .git is a file pointing at the real git dir
      const target = (await host.readText(dotGit))?.match(/^gitdir:\s*(.+)$/m)?.[1].trim();
      if (target) gitDir = /^([a-zA-Z]:)?[\\/]/.test(target) ? target : host.join(d, target);
    }
    if (!gitDir) continue;
    const head = (await host.readText(host.join(gitDir, 'HEAD')))?.trim();
    if (!head) return null;
    const ref = head.match(/^ref:\s*refs\/heads\/(.+)$/)?.[1];
    return ref ?? head.slice(0, 7);
  }
  return null;
}
