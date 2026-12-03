import type { HostOps } from '../host/types.ts';
import type { Choice, ExistingSession, Item, Msg, PendingAnswer, PendingBody } from '../../src/types.ts';

export interface ConfigDirCandidate {
  dir: string;
  /** null = this agent can't tell */
  loggedIn: boolean | null;
}

export interface StartSessionOptions {
  host: HostOps;
  executable: string;
  cwd: string;
  /** null = the agent's default folder */
  configDir: string | null;
  /** The agent's own session id, to resume */
  resume?: string;
  model?: string | null;
  mode?: string | null;
}

export type ListedSession = Omit<ExistingSession, 'cwd' | 'worktree'>;

export interface ListOptions {
  host: HostOps;
  executable: string;
  cwd: string;
  configDir: string | null;
}

export interface HistoryOptions extends ListOptions {
  agentSessionId: string;
}

/** What an agent module reports to the Hub, split the way ACP's session/update is. */
export interface SessionCallbacks {
  /** Add or replace (same id) one piece of conversation content */
  item(item: Item): void;
  /** Only the fields that changed */
  info(info: { agentSessionId?: string; title?: string; model?: string | null; models?: Choice[]; mode?: string | null; modes?: Choice[] }): void;
  status(status: 'working' | 'idle'): void;
  /** Rejects when signal aborts (the agent withdrew the request) */
  ask(body: PendingBody, signal: AbortSignal): Promise<PendingAnswer>;
  /** error is set when the process ended abnormally */
  exit(error?: Msg): void;
}

/** A running conversation: ACP's session/prompt, cancel, set_mode, set_model. */
export interface AgentSession {
  prompt(text: string): void;
  cancel(): Promise<void>;
  setMode(modeId: string): Promise<void>;
  setModel(modelId: string): Promise<void>;
  close(): void;
}

/**
 * One agent kind. Add an agent by implementing this in its own file and listing it in index.ts.
 * Touch the machine only through `host` so the module works unchanged on remote machines
 * (exception: the Claude SDK spawns its own process).
 */
export interface AgentAdapter {
  /** Stored in the database; never change it */
  kind: string;
  label: string;
  command: string;
  /** Display only: 'acp' or the vendor's SDK */
  protocol: string;
  supportsConfigDir: boolean;
  /** Permission mode new conversations start in */
  autoMode?: string;

  defaultConfigDir(host: HostOps): string;
  detect(host: HostOps): Promise<{ path: string; version?: string } | null>;
  findConfigDirs(host: HostOps): Promise<ConfigDirCandidate[]>;
  /** Must only check that a file or field exists; never read or return credentials */
  isLoggedIn(host: HostOps, configDir: string): Promise<boolean | null>;

  startSession(opts: StartSessionOptions, cb: SessionCallbacks): AgentSession;
  /** The whole conversation so far, read from the agent's own records */
  loadHistory(opts: HistoryOptions): Promise<Item[]>;
  /** Conversations started in opts.cwd, newest first */
  listSessions(opts: ListOptions): Promise<ListedSession[]>;
}
