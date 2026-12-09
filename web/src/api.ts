// Calls to the core's API. Every failure ends up in one of three places:
// - the core cannot be reached, does not answer in time, or answers 5xx → the whole app shows
//   "Can't reach" with Retry;
// - a 502 or 503 with an error body (the core is up; the agent CLI behind it failed) → an
//   ApiError, like the next case;
// - 401 other than a wrong password → signed out, back to /login with a notice;
// - anything else → an ApiError whose message (written by the core) the caller shows.

import { session } from './session'

/** The API version this web app was built for; `GET /api/auth/state` must report the same. */
export const API_VERSION = 1

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

/** The core could not be reached, or failed (5xx). Already shown by the app. */
export class Unreachable extends Error {}

export interface AuthState {
  api: number
  passwordSet: boolean
  signedIn: boolean
}

/** The core's error body `{"error":{"code","message"}}`, or `null` when there is none. */
async function errorBody(res: Response): Promise<ApiError | null> {
  try {
    const body = await res.json()
    const { code, message } = body.error
    if (typeof code !== 'string' || typeof message !== 'string') return null
    return new ApiError(res.status, code, message)
  } catch {
    return null
  }
}

/** How long a request may take before the core counts as unreachable. */
export const TIMEOUT_MS = 10_000
/** For calls that wait for an agent CLI, which the core gives up on after 30 seconds. */
export const SLOW_TIMEOUT_MS = 40_000

function unreachable(): Unreachable {
  session.phase = 'unreachable'
  return new Unreachable()
}

/**
 * One API call. Non-GET requests always carry `Content-Type: application/json`, also without a
 * body: the core refuses anything else. No answer within `timeoutMs` counts as unreachable.
 */
export async function request(
  method: string,
  path: string,
  body?: unknown,
  timeoutMs = TIMEOUT_MS,
): Promise<Response> {
  const controller = new AbortController()
  const init: RequestInit = {
    method,
    credentials: 'same-origin',
    headers: {},
    signal: controller.signal,
  }
  if (method !== 'GET') {
    init.headers = { 'Content-Type': 'application/json' }
    if (body !== undefined) init.body = JSON.stringify(body)
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      controller.abort()
      reject(new Error('timed out'))
    }, timeoutMs)
  })
  let res: Response
  let err: ApiError | null
  try {
    res = await Promise.race([fetch(path, init), timeout])
    // The body is read under the same deadline: a core can stall after the headers.
    err = res.ok ? null : await Promise.race([errorBody(res), timeout])
  } catch {
    throw unreachable()
  } finally {
    clearTimeout(timer)
  }
  if (res.ok) return res
  if (res.status >= 500 && !(err && (res.status === 502 || res.status === 503))) {
    throw unreachable()
  }
  if (!err) err = new ApiError(res.status, '', res.statusText)
  if (err.status === 401 && err.code !== 'WRONG_PASSWORD') {
    session.signedIn = false
    session.signedOutNotice = true
  } else if (err.code === 'NO_PASSWORD') {
    session.passwordSet = false
    session.signedIn = false
  }
  throw err
}

export async function getAuthState(): Promise<AuthState> {
  const res = await request('GET', '/api/auth/state')
  return (await res.json()) as AuthState
}

export async function login(password: string): Promise<void> {
  await request('POST', '/api/auth/login', { password })
}

export async function logout(): Promise<void> {
  await request('POST', '/api/auth/logout')
}

export type AgentStatus = 'ok' | 'not_signed_in' | 'cli_not_found' | 'dir_missing'

export interface Agent {
  id: string
  name: string
  kind: string
  kindName: string
  isDefaultDir: boolean
  dirPath: string
  status: AgentStatus
  hint: string | null
}

export interface AgentKind {
  kind: string
  kindName: string
  /** Whether a folder other than the default one can be used. */
  customDir: boolean
}

export interface FoundCli {
  kind: string
  kindName: string
  path: string
  version: string | null
}

export interface Candidate {
  kind: string
  /** `null` for the kind's default folder. */
  dir: string | null
  label: string
}

export interface ScanResult {
  clis: FoundCli[]
  candidates: Candidate[]
}

export async function listAgents(): Promise<Agent[]> {
  const res = await request('GET', '/api/agents')
  return ((await res.json()) as { agents: Agent[] }).agents
}

export async function listKinds(): Promise<AgentKind[]> {
  const res = await request('GET', '/api/agent-kinds')
  return ((await res.json()) as { kinds: AgentKind[] }).kinds
}

export async function scanAgents(): Promise<ScanResult> {
  const res = await request('GET', '/api/agents/scan')
  return (await res.json()) as ScanResult
}

export async function addAgent(kind: string, dir: string | null, name: string): Promise<Agent> {
  const res = await request('POST', '/api/agents', { kind, dir, name })
  return (await res.json()) as Agent
}

export async function renameAgent(id: string, name: string): Promise<Agent> {
  const res = await request('PATCH', `/api/agents/${encodeURIComponent(id)}`, { name })
  return (await res.json()) as Agent
}

export async function removeAgent(id: string): Promise<void> {
  await request('DELETE', `/api/agents/${encodeURIComponent(id)}`)
}

/** A session on Hub's list. `title` may be empty; `updatedAt` is in unix seconds. */
export interface Session {
  id: string
  agentId: string
  agentName: string
  kindName: string
  agentSessionId: string
  cwd: string
  title: string
  updatedAt: number
}

/** One entry of a conversation. */
export type Item =
  | { type: 'user'; text: string }
  | { type: 'assistant'; text: string; messageId?: string }
  | { type: 'tool'; title: string; ok: boolean | null; toolCallId?: string }

/** An opened session: its conversation (empty and `unavailable` when it cannot be read). */
export interface ItemsView {
  items: Item[]
  unavailable: boolean
  session: Session
}

/** A session found in an agent's own history for a folder. */
export interface ExistingSession {
  agentSessionId: string
  title: string
  updatedAt: number | null
  /** Already on Hub's list. */
  added: boolean
}

/** Hub's sessions, newest change first. */
export async function listSessions(): Promise<Session[]> {
  const res = await request('GET', '/api/sessions')
  return ((await res.json()) as { sessions: Session[] }).sessions
}

/** Reads a session's conversation from the agent's history. */
export async function getItems(id: string): Promise<ItemsView> {
  const res = await request(
    'GET',
    `/api/sessions/${encodeURIComponent(id)}/items`,
    undefined,
    SLOW_TIMEOUT_MS,
  )
  return (await res.json()) as ItemsView
}

/** Takes a session off Hub's list; the agent's history is not touched. */
export async function deleteSession(id: string): Promise<void> {
  await request('DELETE', `/api/sessions/${encodeURIComponent(id)}`)
}

/** The sessions an agent has in its own history for the folder `cwd`. */
export async function listExisting(agentId: string, cwd: string): Promise<ExistingSession[]> {
  const res = await request(
    'GET',
    `/api/agents/${encodeURIComponent(agentId)}/existing-sessions?cwd=${encodeURIComponent(cwd)}`,
    undefined,
    SLOW_TIMEOUT_MS,
  )
  return ((await res.json()) as { sessions: ExistingSession[] }).sessions
}

/** Puts one of an agent's existing sessions on Hub's list. */
export async function importSession(
  agentId: string,
  agentSessionId: string,
  cwd: string,
): Promise<Session> {
  const res = await request(
    'POST',
    '/api/sessions/import',
    { agentId, agentSessionId, cwd },
    SLOW_TIMEOUT_MS,
  )
  return (await res.json()) as Session
}
