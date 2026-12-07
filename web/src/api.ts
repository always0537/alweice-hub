// Calls to the core's API. Every failure ends up in one of three places:
// - the core cannot be reached or answers 5xx → the whole app shows "Can't reach" with Retry;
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

async function errorOf(res: Response): Promise<ApiError> {
  try {
    const body = await res.json()
    return new ApiError(res.status, String(body.error.code), String(body.error.message))
  } catch {
    return new ApiError(res.status, '', res.statusText)
  }
}

/**
 * One API call. Non-GET requests always carry `Content-Type: application/json`, also without a
 * body: the core refuses anything else.
 */
export async function request(method: string, path: string, body?: unknown): Promise<Response> {
  const init: RequestInit = { method, credentials: 'same-origin', headers: {} }
  if (method !== 'GET') {
    init.headers = { 'Content-Type': 'application/json' }
    if (body !== undefined) init.body = JSON.stringify(body)
  }
  let res: Response
  try {
    res = await fetch(path, init)
  } catch {
    session.phase = 'unreachable'
    throw new Unreachable()
  }
  if (res.status >= 500) {
    session.phase = 'unreachable'
    throw new Unreachable()
  }
  if (res.ok) return res
  const err = await errorOf(res)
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
