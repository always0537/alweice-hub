import { randomUUID } from 'node:crypto';
import { adapters, getAdapter } from './agents/index.ts';
import { UserError } from './errors.ts';
import { getMachine } from './machines.ts';
import { db } from './storage.ts';
import type { AgentProfile, AgentProfileView, Choice } from '../src/types.ts';

type Row = {
  id: string;
  machine_id: string;
  name: string;
  kind: string;
  config_dir: string | null;
  default_model: string | null;
  known_models: string | null;
};
const fromRow = (r: Row): AgentProfile => ({
  id: r.id,
  machineId: r.machine_id,
  name: r.name,
  kind: r.kind,
  configDir: r.config_dir,
  defaultModel: r.default_model,
  models: r.known_models ? (JSON.parse(r.known_models) as Choice[]) : [],
});

export async function loadProfiles(): Promise<AgentProfile[]> {
  return (db.prepare('SELECT * FROM profiles ORDER BY created_at').all() as Row[]).map(fromRow);
}

export async function getProfile(id: unknown): Promise<AgentProfile> {
  const p = (await loadProfiles()).find((x) => x.id === id);
  if (!p) throw new UserError(404, 'error.profileNotFound');
  return p;
}

async function toView(p: AgentProfile): Promise<AgentProfileView> {
  const adapter = adapters.find((a) => a.kind === p.kind);
  const { host } = getMachine(p.machineId);
  if (!adapter) return { ...p, label: p.kind, protocol: '', resolvedConfigDir: p.configDir ?? '', loggedIn: null };
  const resolvedConfigDir = p.configDir ?? adapter.defaultConfigDir(host);
  return { ...p, label: adapter.label, protocol: adapter.protocol, resolvedConfigDir, loggedIn: await adapter.isLoggedIn(host, resolvedConfigDir) };
}

export async function listProfiles(machineId?: string): Promise<AgentProfileView[]> {
  const all = await loadProfiles();
  return Promise.all(all.filter((p) => !machineId || p.machineId === machineId).map(toView));
}

function cleanName(raw: unknown) {
  const name = typeof raw === 'string' ? raw.trim() : '';
  if (!name) throw new UserError(400, 'error.nameRequired');
  if (name.length > 40) throw new UserError(400, 'error.nameTooLong', { max: 40 });
  return name;
}

/** Unique across machines: the new-session menu lists every machine's agents together. */
function assertUniqueName(profiles: AgentProfile[], name: string, exceptId?: string) {
  if (profiles.some((p) => p.id !== exceptId && p.name.toLowerCase() === name.toLowerCase())) {
    throw new UserError(409, 'error.nameTaken', { name });
  }
}

export async function addProfile(
  machineId: string,
  input: { name?: unknown; kind?: unknown; configDir?: unknown },
): Promise<AgentProfileView> {
  const { host } = getMachine(machineId);
  const adapter = getAdapter(input.kind);
  const name = cleanName(input.name);

  if (!(await adapter.detect(host))) {
    throw new UserError(400, 'error.agentNotInstalled', { agent: adapter.label, command: adapter.command });
  }

  let configDir: string | null = null;
  const rawDir = typeof input.configDir === 'string' ? input.configDir.trim() : '';
  if (rawDir) {
    if (!adapter.supportsConfigDir) throw new UserError(400, 'error.configDirUnsupported', { agent: adapter.label });
    configDir = host.resolvePath(rawDir);
    if (!(await host.isDir(configDir))) throw new UserError(400, 'error.dirNotFound', { path: configDir });
    if (host.samePath(configDir, adapter.defaultConfigDir(host))) configDir = null;
  }

  const profiles = await loadProfiles();
  assertUniqueName(profiles, name);
  const target = configDir ?? adapter.defaultConfigDir(host);
  const dup = profiles.find(
    (p) => p.machineId === machineId && p.kind === adapter.kind && host.samePath(p.configDir ?? adapter.defaultConfigDir(host), target),
  );
  if (dup) throw new UserError(409, 'error.configDirTaken', { name: dup.name });

  const profile: AgentProfile = { id: randomUUID(), machineId, name, kind: adapter.kind, configDir, defaultModel: null, models: [] };
  db.prepare('INSERT INTO profiles (id, machine_id, name, kind, config_dir, created_at) VALUES (?, ?, ?, ?, ?, ?)').run(
    profile.id,
    machineId,
    name,
    profile.kind,
    configDir,
    Date.now(),
  );
  return toView(profile);
}

function findOn(profiles: AgentProfile[], machineId: string, id: string) {
  const p = profiles.find((x) => x.id === id && x.machineId === machineId);
  if (!p) throw new UserError(404, 'error.profileNotFound');
  return p;
}

export async function updateProfile(
  machineId: string,
  id: string,
  input: { name?: unknown; defaultModel?: unknown },
): Promise<AgentProfileView> {
  const profiles = await loadProfiles();
  const target = findOn(profiles, machineId, id);
  if (input.name !== undefined) {
    const name = cleanName(input.name);
    assertUniqueName(profiles, name, id);
    target.name = name;
  }
  if (input.defaultModel !== undefined) {
    const model = typeof input.defaultModel === 'string' ? input.defaultModel : null;
    if (input.defaultModel !== null && !target.models.some((m) => m.id === model)) throw new UserError(400, 'error.unknownModel');
    target.defaultModel = model;
  }
  db.prepare('UPDATE profiles SET name = ?, default_model = ? WHERE id = ?').run(target.name, target.defaultModel, id);
  return toView(target);
}

/** Kept so Agent settings can offer them as the default model */
export function rememberModels(id: string, models: Choice[]) {
  db.prepare('UPDATE profiles SET known_models = ? WHERE id = ?').run(JSON.stringify(models), id);
}

export async function removeProfile(machineId: string, id: string) {
  const profiles = await loadProfiles();
  findOn(profiles, machineId, id);
  db.prepare('DELETE FROM profiles WHERE id = ?').run(id);
}
