// Data shapes shared by the browser and the server. Conversation concepts follow ACP
// (Agent Client Protocol): modes, models and permission options come from the agent itself;
// the Hub never hard-codes any agent's values.

export type Status = 'working' | 'waiting' | 'idle' | 'error' | 'ended';

/**
 * A message the browser shows to the user, as a key into the locale files plus parameters.
 * The server never sends display text, so every message follows the user's language.
 */
export interface Msg {
  key: string;
  params?: Record<string, string | number>;
}

/**
 * Agent kind id (e.g. 'claude', 'agy'). Which kinds exist is decided by server/agents/;
 * the browser never lists or hard-codes them, names and capabilities come from the API.
 */
export type AgentKind = string;

export interface Machine {
  id: string;
  name: string;
  address: string;
  /** The machine the Hub runs on */
  local?: boolean;
  /** Identifying color, used for the sidebar group and the conversation header */
  color: string;
  /** Reached over SSH: user@host or a ~/.ssh/config alias; port null leaves it to ssh_config */
  ssh?: { target: string; port: number | null; os: MachineOs };
}

/** Chosen when the machine is added and checked against what it reports */
export type MachineOs = 'linux' | 'darwin' | 'windows';

/** What the Hub found on a machine reached over SSH */
export interface RemoteStatus {
  /** uname -s / uname -m, or Windows and PROCESSOR_ARCHITECTURE */
  os: string;
  arch: string;
  /** The package that fits it; null when there is none */
  target: string | null;
  installed: boolean;
  /** Its Hub version; null when it can't run (e.g. a missing system library) */
  version: string | null;
  running: boolean;
  autostart: boolean | null;
  linger: boolean | null;
  /** This Hub's version, which an install or update puts there */
  currentVersion: string;
  /** The release page and package of this Hub's version for that machine, for installing by hand; null when no package fits */
  release: { page: string; file: string } | null;
}

/** What a scan found for one agent kind on one machine */
export interface AgentInfo {
  kind: AgentKind;
  label: string;
  /** How the Hub talks to it: 'acp' or the vendor's own SDK (e.g. 'claude-sdk') */
  protocol: string;
  installed: boolean;
  path?: string;
  version?: string;
  /** Whether a config folder can be chosen (multiple accounts) */
  supportsConfigDir: boolean;
  defaultConfigDir: string;
  /** Candidate config folders, offered as suggestions in the path field */
  configDirs: { dir: string; loggedIn: boolean | null }[];
}

/** A registered agent: machine + kind + config folder + a name the user picked. One kind can be registered several times (accounts) */
export interface AgentProfile {
  id: string;
  machineId: string;
  name: string;
  kind: AgentKind;
  /** null = the agent's default folder */
  configDir: string | null;
  /** Model new conversations start with; null = the agent's own default */
  defaultModel: string | null;
  /** The model list this agent last reported, for picking defaultModel without starting it */
  models: Choice[];
}

/** A registered agent as the API returns it, with display-only fields that are not stored */
export interface AgentProfileView extends AgentProfile {
  label: string;
  protocol: string;
  /** The folder actually used (the default folder when configDir is null) */
  resolvedConfigDir: string;
  loggedIn: boolean | null;
}

export interface DirListing {
  path: string;
  /** null = already at the top */
  parent: string | null;
  dirs: string[];
  /** File system roots (drives on Windows), for jumping to another drive */
  roots: string[];
}

/**
 * An option the agent offers (a mode or a model), like ACP's SessionMode / ModelInfo.
 * Agents that report their own names fill label; options the Hub defines for an agent set key
 * instead, and the browser looks up `${key}.label` / `${key}.description` in the locale files.
 */
/** Where a new conversation starts when opened from a machine or folder in the sidebar */
/** A conversation in the agent's own records that the Hub doesn't list yet */
export interface ExistingSession {
  agentSessionId: string;
  title: string | null;
  updatedAt: number;
  /** The folder it runs in: the one asked about, or the same folder in one of the repository's worktrees */
  cwd: string;
  /** Folder name of that worktree; null in the folder asked about */
  worktree: string | null;
}

export interface NewSessionPreset {
  machineId: string;
  cwd?: string;
}

export interface Choice {
  id: string;
  label: string;
  description?: string;
  key?: string;
}

export interface Session {
  id: string;
  machineId: string;
  profileId: string;
  agent: AgentKind;
  agentName: string;
  /** null until the first message (or a title from the agent) */
  title: string | null;
  /** Folder name of the git worktree cwd is in */
  worktree?: string | null;
  /** The same folder in the repository's main checkout, when cwd is in a worktree; the sidebar groups by it */
  mainCwd?: string | null;
  /** Display name set in the Hub; shown instead of title and never sent to the agent */
  name?: string | null;
  cwd: string;
  /** Git branch of cwd; null when it isn't a repository */
  branch?: string | null;
  status: Status;
  /** Current model; null until the agent reports one */
  model: string | null;
  models: Choice[];
  mode: string | null;
  modes: Choice[];
  /** What the agent is waiting on; when there are several they queue and show one at a time */
  pending: Pending | null;
  createdAt: number;
  updatedAt: number;
  error?: Msg;
}

export type Item =
  | { kind: 'user'; id: string; text: string }
  | { kind: 'text'; id: string; text: string; streaming?: boolean }
  | { kind: 'thinking'; id: string; text: string }
  | {
      kind: 'tool';
      id: string;
      /** The tool's own name (Bash, Edit, run_command…) */
      name: string;
      /** ACP ToolKind when the agent reports one (read, edit, execute…) */
      toolKind?: string;
      /** One-line summary from the agent (ACP title), e.g. `echo hi` */
      title?: string;
      input: Record<string, unknown>;
      result?: { text: string; isError?: boolean };
      running?: boolean;
    }
  | { kind: 'plan'; id: string; entries: PlanEntry[] }
  | { kind: 'notice'; id: string; msg: Msg; tone?: 'info' | 'error'; /** Shown when the notice is opened */ detail?: string };

/** One entry of the agent's to-do list, as in ACP's PlanEntry (Claude's TodoWrite / TaskCreate are converted to this) */
export interface PlanEntry {
  content: string;
  status: 'pending' | 'in_progress' | 'completed';
}

export interface QuestionOption { label: string; description: string }
export interface Question { header: string; question: string; multiSelect: boolean; options: QuestionOption[] }

/** One permission option. kind follows ACP's PermissionOptionKind; key works like Choice.key */
export interface PermissionOption {
  id: string;
  label: string;
  kind: 'allow_once' | 'allow_always' | 'reject_once' | 'reject_always';
  key?: string;
}

/** What the agent stopped to ask. question and plan are only used by some agents */
export type PendingBody =
  | {
      kind: 'permission';
      /** The tool it wants to use, shown the same way as a tool card */
      tool: { name: string; toolKind?: string; title?: string };
      detail: string;
      options: PermissionOption[];
    }
  | { kind: 'question'; questions: Question[] }
  | { kind: 'plan'; plan: string };

export type Pending = PendingBody & { id: string };

export type PendingAnswer =
  | { kind: 'permission'; optionId: string }
  /** Question text → answer; multiple choices are joined with ", " */
  | { kind: 'question'; answers: Record<string, string> }
  | { kind: 'plan'; approve: boolean; feedback?: string };

/** Events /api/events pushes to the browser */
export type HubEvent =
  | { type: 'session'; session: Session }
  | { type: 'item'; sessionId: string; item: Item }
  /** Replace a conversation's whole content (e.g. the full history read on resume) */
  | { type: 'items'; sessionId: string; items: Item[] }
  | { type: 'removed'; sessionId: string };

/** One entry of a folder under a conversation's working folder; path is relative to it, with / */
export interface FileEntry {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  mtime: number;
}

interface FileBase {
  path: string;
  size: number;
  mtime: number;
}

export type FileView =
  | (FileBase & { kind: 'text'; text: string; /** Only the first TEXT_MAX bytes were read */ truncated: boolean })
  | (FileBase & { kind: 'image'; mime: string })
  | (FileBase & { kind: 'binary' })
  | (FileBase & { kind: 'tooLarge'; limit: number });
