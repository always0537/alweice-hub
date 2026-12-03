// Claude Code has no ACP, so its SDK messages are translated into the same SessionCallbacks here.
import {
  getSessionMessages,
  listSessions,
  query,
  type CanUseTool,
  type PermissionResult,
  type Query,
  type SDKMessage,
  type SDKUserMessage,
  type SessionMessage,
} from '@anthropic-ai/claude-agent-sdk';
import type { Choice, ExistingSession, Item, PlanEntry, Question } from '../../src/types.ts';
import { planStatus } from './common.ts';
import type { AgentSession, HistoryOptions, ListOptions, SessionCallbacks, StartSessionOptions } from './types.ts';

/** The SDK has no list of permission modes */
export const claudeModes: Choice[] = [
  { id: 'default', label: 'Ask every time', key: 'claude.mode.default' },
  { id: 'acceptEdits', label: 'Accept edits', key: 'claude.mode.acceptEdits' },
  { id: 'plan', label: 'Plan', key: 'claude.mode.plan' },
  { id: 'auto', label: 'Auto', key: 'claude.mode.auto' },
];

type ToolItem = Extract<Item, { kind: 'tool' }>;
type Json = Record<string, unknown>;

/** Streaming input keeps the query open; interrupt, setModel etc. only work in this mode */
function inputQueue() {
  const buf: SDKUserMessage[] = [];
  let wake: (() => void) | null = null;
  let ended = false;
  return {
    push(m: SDKUserMessage) {
      buf.push(m);
      wake?.();
    },
    end() {
      ended = true;
      wake?.();
    },
    async *[Symbol.asyncIterator]() {
      while (true) {
        if (buf.length > 0) {
          yield buf.shift()!;
          continue;
        }
        if (ended) return;
        await new Promise<void>((r) => (wake = r));
        wake = null;
      }
    },
  };
}

/**
 * - Drop inherited CLAUDECODE / CLAUDE_CODE_*: if the Hub was started from inside Claude Code they make the
 *   child act as a nested session (which, among other things, stops saving the transcript)
 * - CLAUDE_CODE_ENTRYPOINT=local-agent: otherwise the CLI's /resume picker hides SDK sessions
 * - CLAUDE_CODE_ENABLE_TODO_TOOLS=1: the SDK has no TaskCreate/TaskUpdate without it
 */
export function claudeEnv(base: Record<string, string | undefined>, configDir: string | null) {
  const env: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(base)) if (k !== 'CLAUDECODE' && !k.startsWith('CLAUDE_CODE_')) env[k] = v;
  env.CLAUDE_CODE_ENTRYPOINT = 'local-agent';
  env.CLAUDE_CODE_ENABLE_TODO_TOOLS = '1';
  if (configDir) env.CLAUDE_CONFIG_DIR = configDir;
  else delete env.CLAUDE_CONFIG_DIR;
  return env;
}

/**
 * Claude's to-do tools, folded into an ACP plan. TodoWrite resends the whole list; TaskCreate/TaskUpdate change
 * one entry at a time, and a new entry's id is only known from the tool result.
 */
const TODO_TOOLS = new Set(['TodoWrite', 'TaskCreate', 'TaskUpdate']);

function todoTracker() {
  const tasks = new Map<string, PlanEntry>();
  /** tool_use id → subject, for TaskCreate calls without a result yet */
  const creating = new Map<string, string>();
  return {
    /** The new full list, or null if unchanged */
    onCall(name: string, toolUseId: string, input: Json): PlanEntry[] | null {
      if (name === 'TodoWrite') {
        const todos = Array.isArray(input.todos) ? (input.todos as Json[]) : [];
        return todos.map((t) => ({ content: String(t.content ?? ''), status: planStatus(String(t.status)) }));
      }
      if (name === 'TaskCreate') {
        creating.set(toolUseId, String(input.subject ?? ''));
        return null;
      }
      const id = String(input.taskId ?? '');
      const task = tasks.get(id);
      if (!task) return null;
      if (input.status === 'deleted') tasks.delete(id);
      else tasks.set(id, { content: typeof input.subject === 'string' ? input.subject : task.content, status: input.status ? planStatus(String(input.status)) : task.status });
      return [...tasks.values()];
    },
    onResult(toolUseId: string, structured: unknown, text: string, isError: boolean): PlanEntry[] | null {
      const subject = creating.get(toolUseId);
      if (subject === undefined) return null;
      creating.delete(toolUseId);
      if (isError) return null;
      const id = String(((structured as Json | undefined)?.task as Json | undefined)?.id ?? /#(\d+)/.exec(text)?.[1] ?? '');
      if (!id) return null;
      tasks.set(id, { content: subject, status: 'pending' });
      return [...tasks.values()];
    },
  };
}

function resultText(content: unknown): string {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content.map((c) => ((c as Json)?.type === 'text' ? String((c as Json).text ?? '') : '')).join('\n');
}

/** Claude API messages → Items. Shared by live sessions and history so both render the same. */
function itemMapper(emit: (item: Item) => void) {
  const tools = new Map<string, ToolItem>();
  const todos = todoTracker();
  let seq = 0;
  let streaming: Extract<Item, { kind: 'text' }> | null = null;
  /** One plan card per turn */
  let planId: string | null = null;
  const newId = (p: string) => `${p}-${Date.now().toString(36)}-${seq++}`;

  const showPlan = (entries: PlanEntry[] | null) => {
    if (!entries) return;
    planId ??= newId('plan');
    emit({ kind: 'plan', id: planId, entries });
  };

  function endStream(finalText?: string) {
    if (!streaming) return;
    emit({ ...streaming, text: finalText ?? streaming.text, streaming: false });
    streaming = null;
  }

  return {
    newId,
    endStream,
    newTurn() {
      endStream();
      planId = null;
    },
    startText() {
      endStream();
      streaming = { kind: 'text', id: newId('t'), text: '', streaming: true };
    },
    appendText(text: string) {
      if (!streaming) return;
      streaming.text += text;
      emit({ ...streaming });
    },
    assistant(content: Json[]) {
      for (const block of content) {
        if (block.type === 'text') {
          const text = String(block.text ?? '');
          if (streaming) endStream(text);
          else if (text) emit({ kind: 'text', id: newId('t'), text });
        } else if (block.type === 'thinking') {
          // Usually empty: thinking text is redacted by default
          const text = String(block.thinking ?? '');
          if (text) emit({ kind: 'thinking', id: newId('th'), text });
        } else if (block.type === 'tool_use') {
          endStream();
          const id = String(block.id);
          if (TODO_TOOLS.has(String(block.name))) {
            showPlan(todos.onCall(String(block.name), id, (block.input as Json) ?? {}));
            continue;
          }
          const item: ToolItem = { kind: 'tool', id: `tool-${id}`, name: String(block.name), input: (block.input as Json) ?? {}, running: true };
          tools.set(id, item);
          emit(item);
        }
      }
    },
    /** structured is the SDK's tool_use_result, absent from transcripts */
    toolResults(content: Json[], structured?: unknown) {
      for (const block of content) {
        if (block.type !== 'tool_result') continue;
        const id = String(block.tool_use_id);
        const text = resultText(block.content);
        showPlan(todos.onResult(id, structured, text, block.is_error === true));
        const tool = tools.get(id);
        if (!tool) continue;
        const next: ToolItem = { ...tool, running: false, result: { text, isError: block.is_error === true } };
        tools.set(id, next);
        emit(next);
      }
    },
    /** Tools still running at this point were interrupted */
    settle() {
      endStream();
      for (const t of tools.values()) if (t.running) emit({ ...t, running: false });
      tools.clear();
    },
  };
}

/** null for messages Claude Code injects itself (command output, skill text, reminders) */
// getSessionMessages drops the transcript's isCompactSummary and origin flags, so Claude Code's own
// entries are recognised by their text (checked against CLI 2.1.335 transcripts).
const COMPACT_PREFIX = 'This session is being continued from a previous conversation';

export function userText(
  content: unknown,
): { text: string } | { interrupted: true } | { compacted: string } | { task: string } | null {
  const text =
    typeof content === 'string'
      ? content
      : Array.isArray(content) && content.every((c) => (c as Json)?.type === 'text')
        ? content.map((c) => String((c as Json).text ?? '')).join('\n')
        : null;
  if (!text?.trim()) return null;
  if (text.startsWith('[Request interrupted by user')) return { interrupted: true };
  // Slash commands typed in the terminal are stored as tags
  const cmd = /<command-name>([^<]*)<\/command-name>/.exec(text);
  if (cmd) return { text: `${cmd[1]} ${/<command-args>([^<]*)<\/command-args>/.exec(text)?.[1] ?? ''}`.trim() };
  if (text.startsWith(COMPACT_PREFIX)) return { compacted: text.replace(/<system-reminder>[\s\S]*?<\/system-reminder>\s*/g, '') };
  if (text.trimStart().startsWith('<task-notification>')) {
    const summary = /<summary>([\s\S]*?)<\/summary>/.exec(text)?.[1].trim();
    return summary ? { task: summary } : null;
  }
  if (/^<(local-command-|command-message|system-reminder)/.test(text.trimStart())) return null;
  return { text };
}

// getSessionMessages and listSessions read process.env.CLAUDE_CONFIG_DIR on every call and take no option for it,
// so it is swapped in for one read at a time. Spawned sessions get it explicitly from claudeEnv.
let readLock: Promise<unknown> = Promise.resolve();

function withConfigDir<T>(configDir: string | null, read: () => Promise<T>): Promise<T> {
  const run = async () => {
    const saved = process.env.CLAUDE_CONFIG_DIR;
    if (configDir) process.env.CLAUDE_CONFIG_DIR = configDir;
    else delete process.env.CLAUDE_CONFIG_DIR;
    try {
      return await read();
    } finally {
      if (saved === undefined) delete process.env.CLAUDE_CONFIG_DIR;
      else process.env.CLAUDE_CONFIG_DIR = saved;
    }
  };
  const p = readLock.then(run, run);
  readLock = p.catch(() => {});
  return p;
}

export function loadClaudeHistory(opts: HistoryOptions): Promise<Item[]> {
  return withConfigDir(opts.configDir, () => getSessionMessages(opts.agentSessionId, { dir: opts.cwd })).then(messagesToItems);
}

export async function listClaudeSessions(opts: ListOptions): Promise<ExistingSession[]> {
  const list = await withConfigDir(opts.configDir, () => listSessions({ dir: opts.cwd, includeWorktrees: false, includeProgrammatic: false }));
  return list
    .map((s) => ({ agentSessionId: s.sessionId, title: s.customTitle || s.summary || null, updatedAt: s.lastModified }))
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

export function messagesToItems(messages: SessionMessage[]): Item[] {
  const items: Item[] = [];
  const byId = new Map<string, number>();
  const push = (item: Item) => {
    const i = byId.get(item.id);
    if (i === undefined) byId.set(item.id, items.push(item) - 1);
    else items[i] = item;
  };
  const map = itemMapper(push);
  for (const m of messages) {
    // Subagent content stays out of the main conversation
    if (m.parent_tool_use_id) continue;
    const content = (m.message as Json | undefined)?.content;
    if (m.type === 'assistant' && Array.isArray(content)) {
      map.assistant(content as Json[]);
      continue;
    }
    if (m.type !== 'user') continue;
    if (Array.isArray(content) && content.some((c) => (c as Json)?.type === 'tool_result')) {
      map.toolResults(content as Json[]);
      continue;
    }
    const u = userText(content);
    if (!u) continue;
    if ('interrupted' in u) {
      map.settle();
      push({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.interrupted' } });
      continue;
    }
    if ('compacted' in u) {
      map.settle();
      push({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.compacted' }, detail: u.compacted });
      continue;
    }
    if ('task' in u) {
      push({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.taskEnded', params: { summary: u.task } } });
      continue;
    }
    map.newTurn();
    push({ kind: 'user', id: `user-${m.uuid}`, text: u.text });
  }
  map.settle();
  return items;
}

export function startClaudeSession(opts: StartSessionOptions, cb: SessionCallbacks): AgentSession {
  const input = inputQueue();
  const map = itemMapper(cb.item);
  let models: (Choice & { resolved?: string })[] = [];
  let closed = false;
  let stderrTail = '';
  /** The SDK reports full model ids; the list uses aliases such as 'opus' */
  const modelChoice = (model: string) => models.find((m) => m.id === model || m.resolved === model)?.id ?? model;

  const canUseTool: CanUseTool = async (toolName, toolInput, { signal, suggestions }): Promise<PermissionResult> => {
    try {
      if (toolName === 'AskUserQuestion') {
        const questions = (toolInput.questions ?? []) as Question[];
        const a = await cb.ask({ kind: 'question', questions }, signal);
        if (a.kind !== 'question') return { behavior: 'deny', message: 'The user did not answer.' };
        return { behavior: 'allow', updatedInput: { ...toolInput, answers: a.answers } };
      }
      if (toolName === 'ExitPlanMode') {
        const a = await cb.ask({ kind: 'plan', plan: String(toolInput.plan ?? '') }, signal);
        if (a.kind === 'plan' && a.approve) return { behavior: 'allow', updatedInput: toolInput };
        const feedback = a.kind === 'plan' ? a.feedback?.trim() : '';
        return { behavior: 'deny', message: feedback ? `The user rejected the plan: ${feedback}` : 'The user rejected the plan. Do not start; wait for their explanation.' };
      }
      const detail =
        typeof toolInput.command === 'string'
          ? toolInput.command
          : typeof toolInput.file_path === 'string'
            ? toolInput.file_path
            : JSON.stringify(toolInput, null, 2).slice(0, 4000);
      const options = [
        { id: 'allow', label: 'Allow', kind: 'allow_once' as const, key: 'claude.permission.allow' },
        ...(suggestions?.length ? [{ id: 'always', label: 'Always allow', kind: 'allow_always' as const, key: 'claude.permission.always' }] : []),
        { id: 'deny', label: 'Deny', kind: 'reject_once' as const, key: 'claude.permission.deny' },
      ];
      const a = await cb.ask({ kind: 'permission', tool: { name: toolName }, detail, options }, signal);
      if (a.kind !== 'permission' || a.optionId === 'deny') return { behavior: 'deny', message: 'The user denied this action.' };
      return { behavior: 'allow', updatedInput: toolInput, ...(a.optionId === 'always' ? { updatedPermissions: suggestions } : {}) };
    } catch {
      return { behavior: 'deny', message: 'This request was cancelled.' };
    }
  };

  const q: Query = query({
    prompt: input,
    options: {
      cwd: opts.cwd,
      env: claudeEnv(opts.host.env(), opts.configDir),
      // The user's own install, to match the terminal's version. The SDK can't run .cmd wrappers; fall back to its bundled one
      pathToClaudeCodeExecutable: /\.(exe)$/i.test(opts.executable) || !/\.(cmd|bat)$/i.test(opts.executable) ? opts.executable : undefined,
      resume: opts.resume,
      model: opts.model ?? undefined,
      permissionMode: (opts.mode ?? 'default') as never,
      includePartialMessages: true,
      canUseTool,
      stderr: (d) => {
        stderrTail = (stderrTail + d).slice(-2000);
      },
    },
  });

  function onMessage(m: SDKMessage) {
    if ('parent_tool_use_id' in m && m.parent_tool_use_id) return;
    switch (m.type) {
      case 'system':
        if (m.subtype === 'init') cb.info({ agentSessionId: m.session_id, model: modelChoice(m.model), mode: m.permissionMode });
        else if (m.subtype === 'session_state_changed') cb.status(m.state === 'running' ? 'working' : 'idle');
        else if (m.subtype === 'status' && m.permissionMode) cb.info({ mode: m.permissionMode });
        else if (m.subtype === 'compact_boundary') cb.item({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.compacted' } });
        else if (m.subtype === 'task_notification') cb.item({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.taskEnded', params: { summary: m.summary } } });
        return;
      case 'stream_event': {
        const e = m.event as unknown as Json;
        if (e.type === 'content_block_start' && (e.content_block as Json)?.type === 'text') map.startText();
        else if (e.type === 'content_block_delta' && (e.delta as Json)?.type === 'text_delta') map.appendText(String((e.delta as Json).text ?? ''));
        return;
      }
      case 'assistant':
        map.assistant(m.message.content as unknown as Json[]);
        return;
      case 'user': {
        const content = m.message.content;
        if (Array.isArray(content)) map.toolResults(content as unknown as Json[], m.tool_use_result);
        return;
      }
      case 'result':
        map.endStream();
        if (m.subtype !== 'success') cb.item({ kind: 'notice', id: map.newId('n'), msg: { key: 'notice.turnFailed', params: { detail: m.subtype } }, tone: 'error' });
        cb.status('idle');
        return;
      default:
        return;
    }
  }

  (async () => {
    try {
      for await (const m of q) onMessage(m);
      cb.exit();
    } catch (e) {
      if (closed) return cb.exit();
      const tail = stderrTail.trim().split(/\r?\n/).slice(-3).join('\n');
      cb.exit({ key: 'error.agentExited', params: { code: '-', detail: [(e as Error).message, tail].filter(Boolean).join('\n') } });
    }
  })();

  // Only available once the process is up
  q.supportedModels()
    .then((list) => {
      models = list.map((m) => ({ id: m.value, label: m.displayName, description: m.description, resolved: m.resolvedModel }));
      cb.info({ models: models.map(({ id, label, description }) => ({ id, label, description })), ...(opts.model ? { model: modelChoice(opts.model) } : {}) });
    })
    .catch(() => {});
  cb.info({ modes: claudeModes, mode: opts.mode ?? 'default', ...(opts.resume ? { agentSessionId: opts.resume } : {}) });

  return {
    prompt(text) {
      map.newTurn();
      cb.status('working');
      input.push({ type: 'user', message: { role: 'user', content: text }, parent_tool_use_id: null });
    },
    async cancel() {
      await q.interrupt();
    },
    async setMode(modeId) {
      const r = await q.setPermissionMode(modeId as never);
      cb.info({ mode: (r as { mode?: string } | undefined)?.mode ?? modeId });
    },
    async setModel(modelId) {
      await q.setModel(modelId);
      cb.info({ model: modelId });
    },
    close() {
      if (closed) return;
      closed = true;
      input.end();
      q.close();
    },
  };
}
