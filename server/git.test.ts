import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { gitBranch } from './git.ts';
import { localHost } from './host/local.ts';
import type { HostOps } from './host/types.ts';

let root: string;
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'git-test-'));
});
afterEach(() => rm(root, { recursive: true, force: true }));

async function repo(head: string) {
  const dir = join(root, 'repo');
  await mkdir(join(dir, '.git'), { recursive: true });
  await writeFile(join(dir, '.git', 'HEAD'), head);
  return dir;
}

describe('gitBranch', () => {
  it('reads the branch from .git/HEAD', async () => {
    expect(await gitBranch(localHost, await repo('ref: refs/heads/feature/login\n'))).toBe('feature/login');
  });

  it('finds the repository from a subfolder', async () => {
    const dir = await repo('ref: refs/heads/main\n');
    const deep = join(dir, 'src', 'deep');
    await mkdir(deep, { recursive: true });
    expect(await gitBranch(localHost, deep)).toBe('main');
  });

  it('gives a short hash when HEAD is detached', async () => {
    expect(await gitBranch(localHost, await repo('a1b2c3d4e5f60718293a4b5c6d7e8f9012345678\n'))).toBe('a1b2c3d');
  });

  it('follows a relative gitdir file (worktree)', async () => {
    const wt = join(root, 'wt');
    const gitDir = join(root, 'main', '.git', 'worktrees', 'wt');
    await mkdir(wt, { recursive: true });
    await mkdir(gitDir, { recursive: true });
    await writeFile(join(gitDir, 'HEAD'), 'ref: refs/heads/wt-branch\n');
    await writeFile(join(wt, '.git'), 'gitdir: ../main/.git/worktrees/wt\n');
    expect(await gitBranch(localHost, wt)).toBe('wt-branch');
  });

  it('follows an absolute gitdir file', async () => {
    const wt = join(root, 'wt');
    const gitDir = join(root, 'store');
    await mkdir(wt, { recursive: true });
    await mkdir(gitDir, { recursive: true });
    await writeFile(join(gitDir, 'HEAD'), 'ref: refs/heads/abs\n');
    await writeFile(join(wt, '.git'), `gitdir: ${gitDir}\n`);
    expect(await gitBranch(localHost, wt)).toBe('abs');
  });

  it('returns null outside a repository', async () => {
    const empty: HostOps = {
      ...localHost,
      isDir: async () => false,
      isFile: async () => false,
      parentOf: (p) => (p === '/a/b' ? '/a' : null),
    };
    expect(await gitBranch(empty, '/a/b')).toBeNull();
  });
});
