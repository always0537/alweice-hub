import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';
import { listProfiles, rememberModels, updateProfile } from './profiles.ts';
import { db } from './storage.ts';

const configDir = mkdtempSync(join(tmpdir(), 'profile-cfg-'));
const models = [
  { id: 'opus', label: 'Opus' },
  { id: 'sonnet', label: 'Sonnet' },
];

function insert(id: string, name: string) {
  db.prepare('INSERT INTO profiles (id, machine_id, name, kind, config_dir, created_at) VALUES (?, ?, ?, ?, ?, ?)').run(
    id,
    'local',
    name,
    'claude',
    configDir,
    Date.now(),
  );
}

beforeEach(() => {
  db.exec('DELETE FROM profiles');
  insert('p1', 'work');
  insert('p2', 'personal');
});

const rejectsWith = (p: Promise<unknown>, status: number, key: string) => expect(p).rejects.toMatchObject({ status, msg: { key } });

describe('updateProfile', () => {
  it('renames', async () => {
    expect((await updateProfile('local', 'p1', { name: '  office ' })).name).toBe('office');
  });

  it('rejects empty, long and taken names', async () => {
    await rejectsWith(updateProfile('local', 'p1', { name: ' ' }), 400, 'error.nameRequired');
    await rejectsWith(updateProfile('local', 'p1', { name: 'x'.repeat(41) }), 400, 'error.nameTooLong');
    await rejectsWith(updateProfile('local', 'p1', { name: 'PERSONAL' }), 409, 'error.nameTaken');
  });

  it('only accepts a default model the agent has listed', async () => {
    await rejectsWith(updateProfile('local', 'p1', { defaultModel: 'sonnet' }), 400, 'error.unknownModel');
    rememberModels('p1', models);
    expect((await updateProfile('local', 'p1', { defaultModel: 'sonnet' })).defaultModel).toBe('sonnet');
    await rejectsWith(updateProfile('local', 'p1', { defaultModel: 'haiku' }), 400, 'error.unknownModel');
    await rejectsWith(updateProfile('local', 'p1', { defaultModel: 42 }), 400, 'error.unknownModel');
  });

  it('clears the default model with null', async () => {
    rememberModels('p1', models);
    await updateProfile('local', 'p1', { defaultModel: 'opus' });
    expect((await updateProfile('local', 'p1', { defaultModel: null })).defaultModel).toBeNull();
  });

  it('rejects an unknown profile', async () => {
    await rejectsWith(updateProfile('local', 'missing', { name: 'x' }), 404, 'error.profileNotFound');
  });
});

describe('rememberModels', () => {
  it('stores the list with the profile', async () => {
    rememberModels('p2', models);
    const p2 = (await listProfiles('local')).find((p) => p.id === 'p2');
    expect(p2?.models).toEqual(models);
  });
});
