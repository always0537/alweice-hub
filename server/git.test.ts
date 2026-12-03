import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { gitBranch, gitInfo, otherCheckouts } from './git.ts';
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

describe('worktrees', () => {
  /** main/ with linked worktrees wt1 (relative gitdir) and wt2 (absolute), and a removed one git no longer lists */
  async function layout() {
    const main = join(root, 'main');
    await mkdir(join(main, '.git'), { recursive: true });
    await writeFile(join(main, '.git', 'HEAD'), 'ref: refs/heads/main\n');
    for (const [name, gitdirLine] of [
      ['wt1', 'gitdir: ../main/.git/worktrees/wt1\n'],
      ['wt2', `gitdir: ${join(main, '.git', 'worktrees', 'wt2')}\n`],
    ]) {
      const meta = join(main, '.git', 'worktrees', name);
      await mkdir(meta, { recursive: true });
      await writeFile(join(meta, 'HEAD'), `ref: refs/heads/${name}-branch\n`);
      await writeFile(join(meta, 'commondir'), '../..\n');
      await writeFile(join(meta, 'gitdir'), `${join(root, name, '.git')}\n`);
      await mkdir(join(root, name, 'src'), { recursive: true });
      await writeFile(join(root, name, '.git'), gitdirLine);
    }
    await mkdir(join(main, 'src'), { recursive: true });
    await mkdir(join(root, 'removed'), { recursive: true });
    return main;
  }

  it('names the worktree and the same folder in the main checkout', async () => {
    const main = await layout();
    expect(await gitInfo(localHost, join(root, 'wt1', 'src'))).toEqual({ branch: 'wt1-branch', worktree: 'wt1', mainCwd: join(main, 'src') });
    expect(await gitInfo(localHost, join(root, 'wt2'))).toEqual({ branch: 'wt2-branch', worktree: 'wt2', mainCwd: main });
  });

  it('says nothing about worktrees in the main checkout', async () => {
    const main = await layout();
    expect(await gitInfo(localHost, join(main, 'src'))).toEqual({ branch: 'main', worktree: null, mainCwd: null });
  });

  it('finds the other checkouts from the main checkout or from a worktree', async () => {
    const main = await layout();
    expect(await otherCheckouts(localHost, join(main, 'src'))).toEqual([
      { dir: join(root, 'wt1', 'src'), worktree: 'wt1' },
      { dir: join(root, 'wt2', 'src'), worktree: 'wt2' },
    ]);
    expect(await otherCheckouts(localHost, join(root, 'wt2'))).toEqual([
      { dir: main, worktree: null },
      { dir: join(root, 'wt1'), worktree: 'wt1' },
    ]);
  });

  it('treats a submodule (gitdir file without commondir) as its own repository', async () => {
    const sub = join(root, 'sub');
    const store = join(root, 'store');
    await mkdir(sub, { recursive: true });
    await mkdir(store, { recursive: true });
    await writeFile(join(store, 'HEAD'), 'ref: refs/heads/main\n');
    await writeFile(join(sub, '.git'), `gitdir: ${store}\n`);
    expect(await gitInfo(localHost, sub)).toEqual({ branch: 'main', worktree: null, mainCwd: null });
    expect(await otherCheckouts(localHost, sub)).toEqual([]);
  });

  it('has no other checkouts outside git', async () => {
    expect(await otherCheckouts(localHost, root)).toEqual([]);
  });
});
