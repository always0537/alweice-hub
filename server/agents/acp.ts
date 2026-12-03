// ACP client over stdio JSON-RPC (https://agentclientprotocol.com).
// The Hub offers no file system or terminal to the agent; all clientCapabilities are off.
import type { Choice, ExistingSession, Item, Msg, PendingAnswer } from '../../src/types.ts';
import type { HostOps } from '../host/types.ts';
import type { AgentSession, HistoryOptions, ListOptions, SessionCallbacks, StartSessionOptions } from './types.ts';
import { planStatus } from './common.ts';

type Json = Record<string, unknown>;
type ToolItem = Extract<Item, { kind: 'tool' }>;

export interface AcpLaunch {
  /** e.g. ['acp'] */
  args: string[];
  env: Record<string, string | undefined>;
}

const PROTOCOL_VERSION = 1;
const HISTORY_TIMEOUT = 30_000;

const str = (v: unknown) => (typeof v === 'string' ? v : undefined);
const obj = (v: unknown) => (typeof v === 'object' && v !== null && !Array.isArray(v) ? (v as Json) : undefined);

function contentText(content: unknown): string {
  if (!Array.isArray(content)) return '';
  return content
    .map((c) => {
      const o = obj(c);
      if (o?.type === 'content') return str(obj(o.content)?.text) ?? '';
      if (o?.type === 'diff') return `${str(o.path) ?? ''}\n${str(o.newText) ?? ''}`;
      return '';
    })
    .filter(Boolean)
    .join('\n');
}

function choices(list: unknown, idKey: string): Choice[] {
  if (!Array.isArray(list)) return [];
  return list
    .map((x) => obj(x))
    .filter((x): x is Json => !!x && typeof x[idKey] === 'string')
    .map((x) => ({ id: x[idKey] as string, label: str(x.name) ?? (x[idKey] as string), description: str(x.description) }));
}

interface AcpHandlers {
  update(u: Json): void;
  permission(params: Json): Promise<Json>;
  exit(code: number | null, error?: Error): void;
}

function connect(host: HostOps, executable: string, cwd: string, launch: AcpLaunch, h: AcpHandlers) {
  const proc = host.spawn(executable, launch.args, { cwd, env: launch.env });
  let nextId = 1;
  let stderrTail = '';
  const waiting = new Map<number, { resolve: (v: Json) => void; reject: (e: Error) => void }>();
  const send = (msg: Json) => proc.writeLine(JSON.stringify({ jsonrpc: '2.0', ...msg }));

  proc.onLine((line) => {
    let msg: Json;
    try {
      msg = JSON.parse(line) as Json;
    } catch {
      return; // agents sometimes log to stdout
    }
    const id = msg.id;
    if (typeof msg.method === 'string') {
      const params = obj(msg.params) ?? {};
      if (id === undefined) {
        if (msg.method === 'session/update') h.update(obj(params.update) ?? {});
        return;
      }
      if (msg.method === 'session/request_permission') {
        h.permission(params).then((result) => send({ id, result }));
      } else {
        send({ id, error: { code: -32601, message: `Method not supported: ${msg.method}` } });
      }
      return;
    }
    const w = typeof id === 'number' ? waiting.get(id) : undefined;
    if (!w) return;
    waiting.delete(id as number);
    const err = obj(msg.error);
    if (err) w.reject(new Error(str(err.message) ?? 'agent returned an error'));
    else w.resolve(obj(msg.result) ?? {});
  });
  proc.onStderr((t) => {
    stderrTail = (stderrTail + t).slice(-2000);
  });
  proc.onExit((code, error) => {
    for (const w of waiting.values()) w.reject(new Error('agent process exited'));
    waiting.clear();
    h.exit(code, error);
  });

  return {
    request: (method: string, params: Json) =>
      new Promise<Json>((resolve, reject) => {
        const id = nextId++;
        waiting.set(id, { resolve, reject });
        send({ id, method, params });
      }),
    notify: (method: string, params: Json) => send({ method, params }),
    async initialize() {
      const init = await this.request('initialize', {
        protocolVersion: PROTOCOL_VERSION,
        clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
        clientInfo: { name: 'alweice-agent-hub', title: 'Alweice Agent Hub', version: '0.3.0' },
      });
      return obj(init.agentCapabilities) ?? {};
    },
    stderrTail: () => stderrTail.trim().split(/\r?\n/).slice(-3).join('\n'),
    kill: () => proc.kill(),
  };
}

// session/update → Items. Shared by live sessions and history (session/load replay) so both render the same.

export function itemMapper(emit: (item: Item) => void, info: SessionCallbacks['info']) {
  const tools = new Map<string, ToolItem>();
  let seq = 0;
  let turn = 0;
  type Chunked = Extract<Item, { kind: 'text' | 'thinking' | 'user' }>;
  let current: Chunked | null = null;
  const newId = (p: string) => `${p}-${Date.now().toString(36)}-${seq++}`;

  function fresh(kind: Chunked['kind']): Chunked {
    if (kind === 'text') return { kind, id: newId('t'), text: '', streaming: true };
    if (kind === 'user') return { kind, id: newId('u'), text: '' };
    return { kind, id: newId('th'), text: '' };
  }

  function appendChunk(kind: Chunked['kind'], text: string) {
    if (!text) return;
    let cur = current;
    if (!cur || cur.kind !== kind) {
      if (cur?.kind === 'text') emit({ ...cur, streaming: false });
      if (kind === 'user') turn++;
      cur = fresh(kind);
      current = cur;
    }
    cur.text += text;
    emit({ ...cur });
  }

  function endStream() {
    if (current?.kind === 'text' && current.streaming) emit({ ...current, streaming: false });
    current = null;
  }

  /** tool_call and tool_call_update: only the fields present change */
  function upsertTool(u: Json) {
    const id = str(u.toolCallId);
    if (!id) return;
    endStream();
    const prev = tools.get(id);
    const status = str(u.status);
    const kind = str(u.kind);
    const next: ToolItem = {
      kind: 'tool',
      id: `tool-${id}`,
      name: str(u.name) ?? prev?.name ?? kind ?? 'tool',
      toolKind: kind ?? prev?.toolKind,
      title: str(u.title) ?? prev?.title,
      input: obj(u.rawInput) ?? prev?.input ?? {},
      running: status ? status === 'pending' || status === 'in_progress' : (prev?.running ?? true),
      result: prev?.result,
    };
    if (status === 'completed' || status === 'failed') {
      const out = contentText(u.content) || str(obj(u.rawOutput)?.output) || '';
      next.result = { text: out, isError: status === 'failed' };
    }
    tools.set(id, next);
    emit(next);
  }

  return {
    tools,
    newId,
    endStream,
    upsertTool,
    /** Live sessions add the user message themselves; this only starts a new turn (one plan card per turn) */
    newTurn() {
      endStream();
      turn++;
    },
    update(u: Json) {
      switch (u.sessionUpdate) {
        case 'user_message_chunk':
          // Only sent while replaying session/load
          return appendChunk('user', str(obj(u.content)?.text) ?? '');
        case 'agent_message_chunk':
          return appendChunk('text', str(obj(u.content)?.text) ?? '');
        case 'agent_thought_chunk':
          return appendChunk('thinking', str(obj(u.content)?.text) ?? '');
        case 'tool_call':
        case 'tool_call_update':
          return upsertTool(u);
        case 'plan': {
          const entries = (Array.isArray(u.entries) ? u.entries : []).map((e) => {
            const o = obj(e) ?? {};
            return { content: str(o.content) ?? '', status: planStatus(str(o.status)) };
          });
          endStream();
          // The whole plan is resent each time; one card per turn
          return emit({ kind: 'plan', id: `plan-${turn}`, entries });
        }
        case 'current_mode_update':
          return info({ mode: str(u.currentModeId) ?? null });
        case 'session_info_update':
          if (str(u.title)) info({ title: str(u.title) });
          return;
        default:
          return;
      }
    },
  };
}

/** Starts the agent, has session/load replay the conversation, then kills it. */

type Conn = ReturnType<typeof connect>;

/** Starts the agent for one job and always stops it afterwards */
async function oneShot<T>(opts: ListOptions, launch: AcpLaunch, update: (u: Json) => void, job: (conn: Conn, caps: Json) => Promise<T>): Promise<T> {
  let exited: ((e: Error) => void) | null = null;
  const conn = connect(opts.host, opts.executable, opts.cwd, launch, {
    update,
    permission: async () => ({ outcome: { outcome: 'cancelled' } }),
    exit: (code, error) => exited?.(error ?? new Error(`agent exited with code ${code}. ${conn.stderrTail()}`)),
  });
  const died = new Promise<never>((_r, reject) => (exited = reject));
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_r, reject) => (timer = setTimeout(() => reject(new Error('agent did not respond in time')), HISTORY_TIMEOUT)));
  try {
    return await Promise.race([(async () => job(conn, await conn.initialize()))(), died, timeout]);
  } finally {
    clearTimeout(timer);
    exited = null;
    conn.kill();
  }
}

export async function loadAcpHistory(opts: HistoryOptions, launch: AcpLaunch): Promise<Item[]> {
  const items: Item[] = [];
  const byId = new Map<string, number>();
  const emit = (item: Item) => {
    const i = byId.get(item.id);
    if (i === undefined) byId.set(item.id, items.push(item) - 1);
    else items[i] = item;
  };
  const map = itemMapper(emit, () => {});
  await oneShot(opts, launch, (u) => map.update(u), async (conn, caps) => {
    if (!caps.loadSession) throw new Error('agent does not support session/load');
    await conn.request('session/load', { cwd: opts.cwd, mcpServers: [], sessionId: opts.agentSessionId });
  });
  map.endStream();
  return items.map((it) => (it.kind === 'tool' && it.running ? { ...it, running: false } : it));
}

const LIST_PAGES = 10;

interface Listed extends ExistingSession {
  cwd: string;
}

function fetchSessionList(opts: ListOptions, launch: AcpLaunch): Promise<Listed[]> {
  return oneShot(opts, launch, () => {}, async (conn, caps) => {
    if (!obj(caps.sessionCapabilities)?.list) return [];
    const found: Listed[] = [];
    let cursor: string | undefined;
    for (let page = 0; page < LIST_PAGES; page++) {
      const r = await conn.request('session/list', cursor ? { cwd: opts.cwd, cursor } : { cwd: opts.cwd });
      found.push(...acpSessionList(r));
      cursor = str(r.nextCursor);
      if (!cursor) break;
    }
    return found.sort((a, b) => b.updatedAt - a.updatedAt);
  });
}

export interface Latest<T> {
  current?: T;
  pending?: Promise<T>;
}

/** The last result right away (refreshed behind it for next time); waits only when there is none yet */
export function latest<T>(entry: Latest<T>, fetch: () => Promise<T>): Promise<T> {
  const refresh = () =>
    (entry.pending ??= fetch()
      .then((v) => (entry.current = v))
      .finally(() => (entry.pending = undefined)));
  if (entry.current === undefined) return refresh();
  refresh().catch(() => {});
  return Promise.resolve(entry.current);
}

// agy 1.5.22 ignores session/list's cwd and returns every conversation, taking 1-2 s for ~550 of them.
// So the whole list is kept per agent and filtered by folder here.
const sessionLists = new WeakMap<HostOps, Map<string, Latest<Listed[]>>>();

export async function listAcpSessions(opts: ListOptions, launch: AcpLaunch): Promise<ExistingSession[]> {
  let byAgent = sessionLists.get(opts.host);
  if (!byAgent) sessionLists.set(opts.host, (byAgent = new Map()));
  const key = `${opts.executable}\n${opts.configDir ?? ''}`;
  let entry = byAgent.get(key);
  if (!entry) byAgent.set(key, (entry = {}));
  const all = await latest(entry, () => fetchSessionList(opts, launch));
  return all.filter((x) => opts.host.samePath(x.cwd, opts.cwd)).map(({ cwd: _cwd, ...x }) => x);
}

/** agy reports Windows folders as /D:/path */
const acpPath = (p: string) => (/^\/[A-Za-z]:[\\/]/.test(p) ? p.slice(1) : p);

export function acpSessionList(r: Json): Listed[] {
  return (Array.isArray(r.sessions) ? r.sessions : [])
    .map((x) => obj(x))
    .filter((x): x is Json => !!x && typeof x.sessionId === 'string' && typeof x.cwd === 'string')
    .map((x) => {
      const updatedAt = Date.parse(str(x.updatedAt) ?? '');
      return {
        agentSessionId: x.sessionId as string,
        title: str(x.title) || null,
        updatedAt: updatedAt > 0 ? updatedAt : 0,
        cwd: acpPath(x.cwd as string),
      };
    });
}

export function startAcpSession(opts: StartSessionOptions, launch: AcpLaunch, cb: SessionCallbacks): AgentSession {
  let sessionId = '';
  let ready = false;
  let closed = false;
  /** Resuming via session/load replays content the Hub already got from loadHistory */
  let replaying = false;
  let busy = false;
  const queue: string[] = [];
  const asks = new Set<AbortController>();
  let startError: Msg | undefined;

  const map = itemMapper(cb.item, cb.info);

  async function onPermission(params: Json): Promise<Json> {
    const toolCall = obj(params.toolCall) ?? {};
    map.upsertTool(toolCall);
    const tool = map.tools.get(str(toolCall.toolCallId) ?? '');
    const input = obj(toolCall.rawInput) ?? tool?.input ?? {};
    const detail =
      str(input.command) ?? str(input.CommandLine) ?? str(input.path) ?? str(input.file_path) ?? JSON.stringify(input, null, 2).slice(0, 4000);
    const options = (Array.isArray(params.options) ? params.options : [])
      .map((o) => obj(o))
      .filter((o): o is Json => !!o && typeof o.optionId === 'string')
      .map((o) => ({ id: o.optionId as string, label: str(o.name) ?? (o.optionId as string), kind: (str(o.kind) ?? 'allow_once') as never }));
    const ctl = new AbortController();
    asks.add(ctl);
    try {
      const answer = (await cb.ask(
        { kind: 'permission', tool: { name: tool?.name ?? 'tool', toolKind: tool?.toolKind, title: tool?.title }, detail, options },
        ctl.signal,
      )) as PendingAnswer;
      return answer.kind === 'permission' ? { outcome: { outcome: 'selected', optionId: answer.optionId } } : { outcome: { outcome: 'cancelled' } };
    } catch {
      return { outcome: { outcome: 'cancelled' } };
    } finally {
      asks.delete(ctl);
    }
  }

  const conn = connect(opts.host, opts.executable, opts.cwd, launch, {
    update: (u) => !replaying && map.update(u),
    permission: onPermission,
    exit(code, error) {
      for (const a of asks) a.abort();
      if (startError) return cb.exit(startError);
      if (closed) return cb.exit();
      const tail = conn.stderrTail();
      cb.exit(error ? { key: 'error.agentSpawnFailed', params: { detail: error.message } } : { key: 'error.agentExited', params: { code: String(code), detail: tail } });
    },
  });

  function takeSessionInfo(r: Json) {
    const models = obj(r.models);
    const modes = obj(r.modes);
    cb.info({
      agentSessionId: sessionId,
      ...(models ? { models: choices(models.availableModels, 'modelId'), model: str(models.currentModelId) ?? null } : {}),
      ...(modes ? { modes: choices(modes.availableModes, 'id'), mode: str(modes.currentModeId) ?? null } : {}),
    });
  }

  async function pump() {
    if (!ready || busy || closed || queue.length === 0) return;
    busy = true;
    map.newTurn();
    cb.status('working');
    const text = queue.shift()!;
    try {
      const r = await conn.request('session/prompt', { sessionId, prompt: [{ type: 'text', text }] });
      map.endStream();
      if (r.stopReason === 'refusal') cb.item({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.refusal' }, tone: 'error' });
      if (r.stopReason === 'max_tokens' || r.stopReason === 'max_turn_requests') cb.item({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.turnLimit' } });
    } catch (e) {
      map.endStream();
      if (!closed) cb.item({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.turnFailed', params: { detail: (e as Error).message } }, tone: 'error' });
    } finally {
      busy = false;
      if (!closed) {
        if (queue.length > 0) void pump();
        else cb.status('idle');
      }
    }
  }

  (async () => {
    try {
      const caps = await conn.initialize();
      const base = { cwd: opts.cwd, mcpServers: [] };
      let r: Json;
      if (opts.resume) {
        const sessionCaps = obj(caps.sessionCapabilities) ?? {};
        sessionId = opts.resume;
        if (sessionCaps.resume) r = await conn.request('session/resume', { ...base, sessionId });
        else if (caps.loadSession) {
          replaying = true;
          try {
            r = await conn.request('session/load', { ...base, sessionId });
          } finally {
            replaying = false;
          }
        } else throw new Error('agent supports neither session/resume nor session/load');
      } else {
        r = await conn.request('session/new', base);
        sessionId = str(r.sessionId) ?? '';
        if (!sessionId) throw new Error('agent returned no session id');
      }
      takeSessionInfo(r);
      if (opts.mode) await conn.request('session/set_mode', { sessionId, modeId: opts.mode }).then(() => cb.info({ mode: opts.mode })).catch(() => {});
      if (opts.model) await conn.request('session/set_model', { sessionId, modelId: opts.model }).then(() => cb.info({ model: opts.model })).catch(() => {});
      ready = true;
      void pump();
    } catch (e) {
      if (closed) return;
      startError = { key: 'error.sessionStartFailed', params: { detail: (e as Error).message } };
      cb.item({ kind: 'notice', id: map.newId('n'), msg: startError, tone: 'error' });
      closed = true;
      conn.kill();
    }
  })();

  return {
    prompt(text) {
      queue.push(text);
      void pump();
    },
    async cancel() {
      queue.length = 0;
      // Required by ACP: pending permission requests must be answered "cancelled"
      for (const a of asks) a.abort();
      if (sessionId) conn.notify('session/cancel', { sessionId });
    },
    async setMode(modeId) {
      await conn.request('session/set_mode', { sessionId, modeId });
      cb.info({ mode: modeId });
    },
    async setModel(modelId) {
      await conn.request('session/set_model', { sessionId, modelId });
      cb.info({ model: modelId });
    },
    close() {
      if (closed) return;
      closed = true;
      for (const a of asks) a.abort();
      conn.kill();
    },
  };
}
