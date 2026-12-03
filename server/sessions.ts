// Agent processes run inside the Hub process; after a Hub restart every conversation is ended and can be resumed.
// The database stores only the conversation list. Content always comes from the agent's own records.
import { randomUUID } from 'node:crypto';
import { getAdapter } from './agents/index.ts';
import type { AgentSession, SessionCallbacks } from './agents/types.ts';
import { UserError } from './errors.ts';
import { gitInfo, otherCheckouts } from './git.ts';
import { getMachine } from './machines.ts';
import { getProfile, loadProfiles, rememberModels } from './profiles.ts';
import { db } from './storage.ts';
import type { AgentProfile, ExistingSession, HubEvent, Item, Msg, Pending, PendingAnswer, PendingBody, Session } from '../src/types.ts';

interface Ask {
  pending: Pending;
  resolve: (a: PendingAnswer) => void;
  reject: (e: Error) => void;
}

interface Live {
  session: Session;
  profileConfigDir: string | null;
  agentSessionId?: string;
  /** Empty until loaded from the agent */
  items: Item[];
  agent?: AgentSession;
  busy: boolean;
  asks: Ask[];
}

type SessionRecord = Omit<Session, 'pending'> & { agentSessionId?: string; profileConfigDir: string | null };

const lives = new Map<string, Live>();
const listeners = new Set<(e: HubEvent) => void>();
let loaded = false;

export function subscribe(fn: (e: HubEvent) => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

const emit = (e: HubEvent) => listeners.forEach((fn) => fn(e));
const emitSession = (l: Live) => emit({ type: 'session', session: { ...l.session } });

// Streaming updates the same item on every token; batch them every 50ms
const itemFlush = new Map<string, { sessionId: string; item: Item }>();
let flushTimer: ReturnType<typeof setTimeout> | null = null;
function emitItem(sessionId: string, item: Item) {
  itemFlush.set(`${sessionId}/${item.id}`, { sessionId, item });
  flushTimer ??= setTimeout(() => {
    flushTimer = null;
    const batch = [...itemFlush.values()];
    itemFlush.clear();
    for (const b of batch) emit({ type: 'item', ...b });
  }, 50);
}

const upsertSessionRow = db.prepare(
  'INSERT INTO sessions (id, profile_id, updated_at, data) VALUES (?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET updated_at = excluded.updated_at, data = excluded.data',
);

function saveSession(l: Live) {
  const { pending: _p, ...rest } = l.session;
  const record: SessionRecord = { ...rest, agentSessionId: l.agentSessionId, profileConfigDir: l.profileConfigDir };
  upsertSessionRow.run(l.session.id, l.session.profileId, l.session.updatedAt, JSON.stringify(record));
}

function ensureLoaded() {
  if (loaded) return;
  loaded = true;
  const rows = db.prepare('SELECT id, data FROM sessions').all() as { id: string; data: string }[];
  for (const row of rows) {
    const { agentSessionId, profileConfigDir, ...session } = JSON.parse(row.data) as SessionRecord;
    const status = session.status === 'error' ? 'error' : 'ended';
    lives.set(row.id, {
      session: { ...session, status, pending: null },
      agentSessionId,
      profileConfigDir,
      items: [],
      busy: false,
      asks: [],
    });
  }
}

async function refreshGit(l: Live) {
  const git = await gitInfo(getMachine(l.session.machineId).host, l.session.cwd).catch(() => null);
  if (!git) return;
  const s = l.session;
  if (git.branch === (s.branch ?? null) && git.worktree === (s.worktree ?? null) && git.mainCwd === (s.mainCwd ?? null)) return;
  Object.assign(s, git);
  emitSession(l);
  saveSession(l);
}

function touch(l: Live) {
  l.session.updatedAt = Date.now();
  emitSession(l);
  saveSession(l);
}

function refreshStatus(l: Live) {
  if (!l.agent) return;
  l.session.pending = l.asks[0]?.pending ?? null;
  l.session.status = l.asks.length > 0 ? 'waiting' : l.busy ? 'working' : 'idle';
  touch(l);
}

function upsertItem(l: Live, item: Item) {
  const i = l.items.findIndex((x) => x.id === item.id);
  if (i >= 0) l.items[i] = item;
  else l.items.push(item);
  emitItem(l.session.id, item);
}

function notice(l: Live, msg: Msg, tone?: 'error') {
  upsertItem(l, { kind: 'notice', id: `notice-${randomUUID()}`, msg, tone });
}

/** Reports from a process that has since been closed or replaced are dropped. */
function callbacks(l: Live, owner: () => AgentSession | undefined): SessionCallbacks {
  const alive = () => owner() !== undefined && l.agent === owner();
  return {
    item: (item) => alive() && upsertItem(l, item),
    info(info) {
      if (!alive()) return;
      const s = l.session;
      if (info.agentSessionId) l.agentSessionId = info.agentSessionId;
      if (info.title) s.title = info.title;
      if (info.models) {
        s.models = info.models;
        if (info.models.length > 0) rememberModels(s.profileId, info.models);
      }
      if (info.model !== undefined) s.model = info.model;
      if (info.modes) s.modes = info.modes;
      if (info.mode !== undefined) s.mode = info.mode;
      touch(l);
    },
    status(status) {
      if (!alive()) return;
      l.busy = status === 'working';
      refreshStatus(l);
      if (!l.busy) void refreshGit(l);
    },
    ask(body: PendingBody, signal) {
      return new Promise<PendingAnswer>((resolve, reject) => {
        if (!alive()) return reject(new Error('session ended'));
        const ask: Ask = { pending: { ...body, id: randomUUID() } as Pending, resolve, reject };
        l.asks.push(ask);
        signal.addEventListener('abort', () => {
          l.asks = l.asks.filter((a) => a !== ask);
          reject(new Error('cancelled'));
          refreshStatus(l);
        });
        refreshStatus(l);
      });
    },
    exit(error) {
      if (!alive()) return;
      for (const a of l.asks) a.reject(new Error('session ended'));
      l.asks = [];
      l.agent = undefined;
      l.busy = false;
      l.session.pending = null;
      l.session.status = error ? 'error' : 'ended';
      l.session.error = error;
      touch(l);
    },
  };
}

function startAgent(l: Live, profile: AgentProfile, executable: string, resume?: string) {
  const { host } = getMachine(l.session.machineId);
  const adapter = getAdapter(l.session.agent);
  // startSession may report before it returns, so callbacks need an owner already
  let owner: AgentSession = { prompt() {}, async cancel() {}, async setMode() {}, async setModel() {}, close() {} };
  l.agent = owner;
  const agent = adapter.startSession(
    { host, executable, cwd: l.session.cwd, configDir: profile.configDir, resume, model: l.session.model, mode: l.session.mode },
    callbacks(l, () => owner),
  );
  if (l.agent === owner) l.agent = agent;
  owner = agent;
}

function getLive(id: string) {
  const l = lives.get(id);
  if (!l) throw new UserError(404, 'error.sessionNotFound');
  return l;
}

function requireAgent(l: Live) {
  if (!l.agent) throw new UserError(409, 'error.sessionEnded');
  return l.agent;
}

/** Conversations keep the agent's name for display; follow a rename in Agent settings */
export function syncAgentName(profileId: string, name: string) {
  for (const l of lives.values()) {
    if (l.session.profileId !== profileId || l.session.agentName === name) continue;
    l.session.agentName = name;
    emitSession(l);
    saveSession(l);
  }
}

export async function listSessions(): Promise<Session[]> {
  ensureLoaded();
  for (const p of await loadProfiles()) syncAgentName(p.id, p.name);
  await Promise.all([...lives.values()].map(refreshGit));
  return [...lives.values()].map((l) => ({ ...l.session })).sort((a, b) => b.updatedAt - a.updatedAt);
}

async function loadHistory(l: Live): Promise<Item[]> {
  if (!l.agentSessionId) return [];
  const { host } = getMachine(l.session.machineId);
  const adapter = getAdapter(l.session.agent);
  const profile = await getProfile(l.session.profileId).catch(() => null);
  const found = await adapter.detect(host);
  if (!found) throw new UserError(502, 'error.historyAgentMissing', { agent: adapter.label });
  try {
    return await adapter.loadHistory({
      host,
      executable: found.path,
      cwd: l.session.cwd,
      configDir: profile?.configDir ?? l.profileConfigDir,
      agentSessionId: l.agentSessionId,
    });
  } catch (e) {
    throw new UserError(502, 'error.historyFailed', { agent: adapter.label, detail: (e as Error).message });
  }
}

export async function getItems(id: string): Promise<Item[]> {
  ensureLoaded();
  const l = getLive(id);
  if (l.agent) return l.items;
  l.items = await loadHistory(l);
  return l.items;
}

async function resolveExecutable(profile: AgentProfile) {
  const { host } = getMachine(profile.machineId);
  const adapter = getAdapter(profile.kind);
  const found = await adapter.detect(host);
  if (!found) throw new UserError(400, 'error.agentNotInstalled', { agent: adapter.label, command: adapter.command });
  return found.path;
}

async function target(input: { profileId?: unknown; cwd?: unknown }) {
  const profile = await getProfile(input.profileId);
  const { host } = getMachine(profile.machineId);
  const raw = typeof input.cwd === 'string' ? input.cwd.trim() : '';
  if (!raw) throw new UserError(400, 'error.cwdRequired');
  const cwd = host.resolvePath(raw);
  if (!(await host.isDir(cwd))) throw new UserError(400, 'error.dirNotFound', { path: cwd });
  return { profile, host, cwd, executable: await resolveExecutable(profile) };
}

async function unlisted({ profile, host, cwd, executable }: Awaited<ReturnType<typeof target>>): Promise<ExistingSession[]> {
  const adapter = getAdapter(profile.kind);
  const folders = [{ dir: cwd, worktree: null }, ...(await otherCheckouts(host, cwd))];
  let found: ExistingSession[];
  try {
    const perFolder = await Promise.all(
      folders.map(async ({ dir, worktree }) =>
        (await host.isDir(dir))
          ? (await adapter.listSessions({ host, executable, cwd: dir, configDir: profile.configDir })).map((s) => ({ ...s, cwd: dir, worktree }))
          : [],
      ),
    );
    found = perFolder.flat();
  } catch (e) {
    throw new UserError(502, 'error.listFailed', { agent: adapter.label, detail: (e as Error).message });
  }
  const listed = new Set([...lives.values()].map((l) => l.agentSessionId));
  return found.filter((s) => !listed.has(s.agentSessionId)).sort((a, b) => b.updatedAt - a.updatedAt);
}

/** Starts reading every agent's conversation list so the new-conversation dialog has it at hand */
export async function prefetchExistingSessions() {
  for (const profile of await loadProfiles()) {
    const { host } = getMachine(profile.machineId);
    resolveExecutable(profile)
      .then((executable) => getAdapter(profile.kind).listSessions({ host, executable, cwd: host.homeDir, configDir: profile.configDir }))
      .catch(() => {});
  }
}

/** The agent's conversations in that folder, and in the same folder of the repository's other checkouts, that the Hub doesn't list yet */
export async function listExistingSessions(input: { profileId?: unknown; cwd?: unknown }): Promise<ExistingSession[]> {
  ensureLoaded();
  return unlisted(await target(input));
}

/** With agentSessionId, adds and resumes one of listExistingSessions instead of starting a new conversation */
export async function createSession(input: { profileId?: unknown; cwd?: unknown; agentSessionId?: unknown }): Promise<Session> {
  ensureLoaded();
  const t = await target(input);
  const { profile, host, executable } = t;
  const existing = input.agentSessionId === undefined ? undefined : (await unlisted(t)).find((s) => s.agentSessionId === input.agentSessionId);
  if (input.agentSessionId !== undefined && !existing) throw new UserError(409, 'error.existingGone');
  const cwd = existing?.cwd ?? t.cwd;

  const now = Date.now();
  const l: Live = {
    session: {
      id: randomUUID(),
      machineId: profile.machineId,
      profileId: profile.id,
      agent: profile.kind,
      agentName: profile.name,
      title: existing?.title ?? null,
      cwd,
      ...(await gitInfo(host, cwd)),
      status: existing ? 'ended' : 'idle',
      model: profile.defaultModel,
      models: profile.models,
      mode: getAdapter(profile.kind).autoMode ?? null,
      modes: [],
      pending: null,
      createdAt: now,
      updatedAt: now,
    },
    profileConfigDir: profile.configDir,
    agentSessionId: existing?.agentSessionId,
    items: [],
    busy: false,
    asks: [],
  };
  lives.set(l.session.id, l);
  if (existing) return resume(l.session.id);
  startAgent(l, profile, executable);
  touch(l);
  return { ...l.session };
}

export async function sendMessage(id: string, raw: unknown) {
  const l = getLive(id);
  const agent = requireAgent(l);
  const text = typeof raw === 'string' ? raw.trim() : '';
  if (!text) throw new UserError(400, 'error.emptyMessage');
  upsertItem(l, { kind: 'user', id: `user-${randomUUID()}`, text });
  l.session.title ??= text.replace(/\s+/g, ' ').slice(0, 40);
  l.busy = true;
  refreshStatus(l);
  agent.prompt(text);
}

export function answer(id: string, body: Record<string, unknown>) {
  const l = getLive(id);
  requireAgent(l);
  const ask = l.asks.find((a) => a.pending.id === body.pendingId);
  if (!ask) throw new UserError(409, 'error.askGone');
  const a = body.answer as PendingAnswer | undefined;
  if (!a || a.kind !== ask.pending.kind) throw new UserError(400, 'error.badAnswer');
  if (a.kind === 'permission' && !(ask.pending.kind === 'permission' && ask.pending.options.some((o) => o.id === a.optionId))) {
    throw new UserError(400, 'error.noSuchOption');
  }
  l.asks = l.asks.filter((x) => x !== ask);
  ask.resolve(a);
  refreshStatus(l);
}

export async function cancel(id: string) {
  const l = getLive(id);
  await requireAgent(l).cancel();
}

const NAME_MAX = 80;

/** null or an empty string clears the name */
function cleanName(raw: unknown): string | null {
  if (raw === null) return null;
  if (typeof raw !== 'string') throw new UserError(400, 'error.badJson');
  const name = raw.trim();
  if (name.length > NAME_MAX) throw new UserError(400, 'error.nameTooLong', { max: NAME_MAX });
  return name || null;
}

export async function updateSession(id: string, body: Record<string, unknown>): Promise<Session> {
  const l = getLive(id);
  if (body.name !== undefined) {
    l.session.name = cleanName(body.name);
    emitSession(l);
    saveSession(l);
  }
  if (typeof body.mode === 'string' || typeof body.model === 'string') {
    const agent = requireAgent(l);
    try {
      if (typeof body.mode === 'string') await agent.setMode(body.mode);
      if (typeof body.model === 'string') await agent.setModel(body.model);
    } catch (e) {
      throw new UserError(400, 'error.settingRejected', { detail: (e as Error).message });
    }
  }
  return { ...l.session };
}

export async function resume(id: string): Promise<Session> {
  ensureLoaded();
  const l = getLive(id);
  if (l.agent) throw new UserError(409, 'error.sessionRunning');
  if (!l.agentSessionId) throw new UserError(409, 'error.nothingToResume');
  const profile = await getProfile(l.session.profileId).catch(() => {
    throw new UserError(409, 'error.profileRemoved');
  });
  const executable = await resolveExecutable(profile);
  try {
    l.items = await loadHistory(l);
  } catch (e) {
    l.items = [];
    notice(l, e instanceof UserError ? e.msg : { key: 'error.internal' }, 'error');
  }
  emit({ type: 'items', sessionId: l.session.id, items: l.items });
  l.session.status = 'idle';
  l.session.error = undefined;
  notice(l, { key: 'notice.resumed' });
  startAgent(l, profile, executable, l.agentSessionId);
  touch(l);
  void refreshGit(l);
  return { ...l.session };
}

/** Closes the agent process if running. The agent's own record of the conversation is kept. */
export async function removeSession(id: string) {
  ensureLoaded();
  const l = getLive(id);
  const agent = l.agent;
  l.agent = undefined;
  for (const a of l.asks) a.reject(new Error('session removed'));
  agent?.close();
  lives.delete(id);
  db.prepare('DELETE FROM sessions WHERE id = ?').run(id);
  emit({ type: 'removed', sessionId: id });
}

export async function shutdownSessions() {
  for (const l of lives.values()) {
    if (!l.agent) continue;
    const agent = l.agent;
    l.agent = undefined;
    l.session.status = 'ended';
    l.session.pending = null;
    agent.close();
  }
  for (const l of lives.values()) saveSession(l);
}
