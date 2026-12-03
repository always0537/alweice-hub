import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { claude } from './agents/claude.ts';
import { createSession, listExistingSessions, listSessions, syncAgentName, updateSession } from './sessions.ts';
import { db } from './storage.ts';

const cwd = mkdtempSync(join(tmpdir(), 'session-cwd-'));

function insertProfile(id: string, name: string) {
  db.prepare('INSERT INTO profiles (id, machine_id, name, kind, config_dir, created_at) VALUES (?, ?, ?, ?, ?, ?)').run(
    id,
    'local',
    name,
    'claude',
    null,
    Date.now(),
  );
}

function insertSession(id: string, profileId: string, agentName: string) {
  const session = {
    id,
    machineId: 'local',
    profileId,
    agent: 'claude',
    agentName,
    title: null,
    cwd,
    status: 'ended',
    model: null,
    models: [],
    mode: null,
    modes: [],
    createdAt: 1,
    updatedAt: 1,
    profileConfigDir: null,
  };
  db.prepare('INSERT INTO sessions (id, profile_id, updated_at, data) VALUES (?, ?, ?, ?)').run(id, profileId, 1, JSON.stringify(session));
}

insertProfile('p1', 'claude work');
insertProfile('p2', 'agy');
insertSession('s1', 'p1', 'old name');
insertSession('s2', 'p1', 'claude work');
insertSession('s3', 'p2', 'agy');

const names = async () => Object.fromEntries((await listSessions()).map((s) => [s.id, s.agentName]));

describe('agent name on conversations', () => {
  it('follows the name in Agent settings when the list loads', async () => {
    expect(await names()).toEqual({ s1: 'claude work', s2: 'claude work', s3: 'agy' });
  });

  it('renames every conversation of that agent and no other', async () => {
    db.prepare('UPDATE profiles SET name = ? WHERE id = ?').run('office', 'p1');
    syncAgentName('p1', 'office');
    expect(await names()).toEqual({ s1: 'office', s2: 'office', s3: 'agy' });
  });
});

describe('display name', () => {
  const saved = () => JSON.parse((db.prepare('SELECT data FROM sessions WHERE id = ?').get('s1') as { data: string }).data).name;

  it('is set, trimmed and cleared without the agent running', async () => {
    await listSessions();
    expect((await updateSession('s1', { name: '  hub only  ' })).name).toBe('hub only');
    expect(saved()).toBe('hub only');
    expect((await updateSession('s1', { name: '' })).name).toBeNull();
    expect((await updateSession('s1', { name: 'again' })).name).toBe('again');
    expect((await updateSession('s1', { name: null })).name).toBeNull();
    expect(saved()).toBeNull();
  });

  it('rejects names over 80 characters', async () => {
    await expect(updateSession('s1', { name: 'x'.repeat(81) })).rejects.toMatchObject({ status: 400, msg: { key: 'error.nameTooLong' } });
  });

  it('still needs a running agent to change the model', async () => {
    await expect(updateSession('s1', { model: 'm' })).rejects.toMatchObject({ status: 409, msg: { key: 'error.sessionEnded' } });
  });
});

describe('adding an existing conversation', () => {
  vi.spyOn(claude, 'detect').mockResolvedValue({ path: 'claude' });
  vi.spyOn(claude, 'loadHistory').mockResolvedValue([]);
  const start = vi.spyOn(claude, 'startSession').mockReturnValue({ prompt() {}, async cancel() {}, async setMode() {}, async setModel() {}, close() {} });
  vi.spyOn(claude, 'listSessions').mockResolvedValue([
    { agentSessionId: 'a1', title: 'Earlier work', updatedAt: 5 },
    { agentSessionId: 'a2', title: null, updatedAt: 4 },
  ]);

  it("lists the agent's conversations in the folder", async () => {
    expect((await listExistingSessions({ profileId: 'p1', cwd })).map((x) => x.agentSessionId)).toEqual(['a1', 'a2']);
  });

  it('adds one with its title and resumes it', async () => {
    const session = await createSession({ profileId: 'p1', cwd, agentSessionId: 'a1' });
    expect(session).toMatchObject({ title: 'Earlier work', status: 'idle', profileId: 'p1' });
    expect(start.mock.calls.at(-1)?.[0]).toMatchObject({ resume: 'a1', cwd });
  });

  it('no longer offers one the Hub already lists', async () => {
    expect((await listExistingSessions({ profileId: 'p1', cwd })).map((x) => x.agentSessionId)).toEqual(['a2']);
    await expect(createSession({ profileId: 'p1', cwd, agentSessionId: 'a1' })).rejects.toMatchObject({ status: 409, msg: { key: 'error.existingGone' } });
  });
});

describe('conversations in worktrees', () => {
  it('lists them from the main folder and adds one in its worktree, grouped under the main folder', async () => {
    const repoRoot = mkdtempSync(join(tmpdir(), 'session-repo-'));
    const main = join(repoRoot, 'main');
    const wt = join(repoRoot, 'feature');
    const meta = join(main, '.git', 'worktrees', 'feature');
    mkdirSync(meta, { recursive: true });
    mkdirSync(wt);
    writeFileSync(join(main, '.git', 'HEAD'), 'ref: refs/heads/main\n');
    writeFileSync(join(meta, 'HEAD'), 'ref: refs/heads/feature-branch\n');
    writeFileSync(join(meta, 'commondir'), '../..\n');
    writeFileSync(join(meta, 'gitdir'), `${join(wt, '.git')}\n`);
    writeFileSync(join(wt, '.git'), `gitdir: ${meta}\n`);

    vi.mocked(claude.listSessions).mockImplementation(async ({ cwd: dir }) =>
      dir === wt ? [{ agentSessionId: 'w1', title: 'In the worktree', updatedAt: 9 }] : [{ agentSessionId: 'm1', title: 'In main', updatedAt: 3 }],
    );

    expect(await listExistingSessions({ profileId: 'p1', cwd: main })).toEqual([
      { agentSessionId: 'w1', title: 'In the worktree', updatedAt: 9, cwd: wt, worktree: 'feature' },
      { agentSessionId: 'm1', title: 'In main', updatedAt: 3, cwd: main, worktree: null },
    ]);

    const session = await createSession({ profileId: 'p1', cwd: main, agentSessionId: 'w1' });
    expect(session).toMatchObject({ cwd: wt, worktree: 'feature', mainCwd: main, branch: 'feature-branch' });
    expect(vi.mocked(claude.startSession).mock.calls.at(-1)?.[0]).toMatchObject({ resume: 'w1', cwd: wt });
  });
});
