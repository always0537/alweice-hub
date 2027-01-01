import { session } from './session'
import { texts } from './texts'

export type MachineId = 'local' | (string & {})

export function machinePath(m: MachineId, path: string): string {
  if (m === 'local') return path
  return `/api/machines/${encodeURIComponent(m)}${path}`
}

export const API_VERSION = 2

const TEAM_UNREACHABLE = 'TEAM_UNREACHABLE'

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly detail?: string,
    readonly programs?: string[],
  ) {
    super(message)
  }
}

export interface UnreachableMember {
  session: { machine: MachineId | null; id: string }
  title: string
  machine: string
}

export class TeamUnreachable extends ApiError {
  constructor(
    status: number,
    message: string,
    readonly members: UnreachableMember[],
  ) {
    super(status, TEAM_UNREACHABLE, message)
  }
}

export class Unreachable extends Error {}

export const reasonOf = (e: unknown) =>
  e instanceof ApiError ? e.message || texts.httpStatus(e.status) : texts.unreachable

export const isAnswered = (e: unknown) =>
  e instanceof ApiError && e.code !== 'MACHINE_UNREACHABLE'

export interface DeviceInfo {
  id: string
  name: string
  passkey: boolean
  passkeyAvailable: 'yes' | 'needs_https' | 'use_localhost' | 'needs_hostname'
  passkeySetupFree: boolean
}

export interface AuthState {
  api: number
  passwordSet: boolean
  signedIn: boolean
  locked: boolean | null
  lockAfterSecs: number
  device: DeviceInfo | null
}

let lockedHandler: (() => void) | null = null

export function onLocked(handler: () => void): void {
  lockedHandler = handler
}

let startedElsewhereHandler: ((m: MachineId) => void) | null = null

export function onStartedElsewhere(handler: (m: MachineId) => void): void {
  startedElsewhereHandler = handler
}

function apiErrorIn(status: number, body: any): ApiError | null {
  const { code, message, detail, programs } = body?.error ?? {}
  if (typeof code !== 'string' || typeof message !== 'string') return null
  if (code === TEAM_UNREACHABLE && Array.isArray(body.unreachable)) {
    return new TeamUnreachable(status, message, body.unreachable)
  }
  return new ApiError(
    status,
    code,
    message,
    typeof detail === 'string' ? detail : undefined,
    Array.isArray(programs) ? programs.map(String) : undefined,
  )
}

async function errorBody(res: Response): Promise<ApiError | null> {
  try {
    return apiErrorIn(res.status, await res.json())
  } catch {
    return null
  }
}

export const TIMEOUT_MS = 10_000
export const SLOW_TIMEOUT_MS = 40_000
export const LONG_TIMEOUT_MS = 60_000
export const TEAM_TIMEOUT_MS = 180_000

function machineUnreachable(status: number): ApiError {
  return new ApiError(status, 'MACHINE_UNREACHABLE', texts.machineUnreachable)
}

let quietAll = false

export function setQuietAll(on: boolean): void {
  quietAll = on
}

function unreachable(): Unreachable {
  session.phase = 'unreachable'
  return new Unreachable()
}

/** Loading the page again; a test replaces it (jsdom cannot). */
export const page = {
  reload: (): void => location.reload(),
}

export const PROXY_RELOAD_GAP_MS = 30_000
const PROXY_RELOAD_KEY = 'alweice-hub.proxy-reload-at'

/**
 * A sign-in proxy whose sign-in expired sends requests to its own sign-in page, on another
 * origin: fetch cannot go there, only loading the page can.
 */
function proxySignIn(): Unreachable {
  session.phase = 'proxySignIn'
  let last = 0
  try {
    last = Number(sessionStorage.getItem(PROXY_RELOAD_KEY)) || 0
  } catch {
  }
  if (Date.now() - last >= PROXY_RELOAD_GAP_MS) reloadForProxy()
  return new Unreachable()
}

export function reloadForProxy(): void {
  try {
    sessionStorage.setItem(PROXY_RELOAD_KEY, String(Date.now()))
  } catch {
  }
  page.reload()
}

const UPLOAD_HEADERS = {
  'Content-Type': 'application/octet-stream',
  'X-Alweice-Upload': '1',
}

/** `noTimeout`, not a huge `timeoutMs`: browsers fire a timer longer than 2³¹−1 ms at once. */
export async function request(
  method: string,
  path: string,
  body?: unknown,
  timeoutMs = TIMEOUT_MS,
  {
    keepalive = false,
    quiet = false,
    machine = 'local',
    apiErrors = false,
    noTimeout = false,
    raw = false,
  }: {
    keepalive?: boolean
    quiet?: boolean
    machine?: MachineId
    apiErrors?: boolean
    noTimeout?: boolean
    raw?: boolean
  } = {},
): Promise<Response> {
  const controller = new AbortController()
  // Asks Cloudflare Access for a 401 instead of a redirect when its sign-in expired.
  const headers: Record<string, string> = { 'X-Requested-With': 'XMLHttpRequest' }
  const init: RequestInit = {
    method,
    credentials: 'same-origin',
    redirect: 'manual',
    headers,
    signal: controller.signal,
  }
  if (keepalive) init.keepalive = true
  if (raw) {
    Object.assign(headers, UPLOAD_HEADERS)
    init.body = body as string
  } else if (method !== 'GET') {
    headers['Content-Type'] = 'application/json'
    if (body !== undefined) init.body = JSON.stringify(body)
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<never>((_, reject) => {
    if (noTimeout) return
    timer = setTimeout(() => {
      controller.abort()
      reject(new Error('timed out'))
    }, timeoutMs)
  })
  let res: Response
  let err: ApiError | null
  try {
    res = await Promise.race([fetch(machinePath(machine, path), init), timeout])
    const noBody = res.ok || res.type === 'opaqueredirect'
    err = noBody ? null : await Promise.race([errorBody(res), timeout])
  } catch {
    if (machine !== 'local') throw machineUnreachable(0)
    throw quiet || quietAll ? new Unreachable() : unreachable()
  } finally {
    clearTimeout(timer)
  }
  if (res.type === 'opaqueredirect' || (!err && (res.status === 401 || res.status === 403))) {
    throw proxySignIn()
  }
  if (res.ok) return res
  if (machine !== 'local' && res.status >= 500) throw err ?? machineUnreachable(res.status)
  const reasoned = err !== null && (apiErrors || res.status === 502 || res.status === 503)
  if (res.status >= 500 && !reasoned) {
    throw quiet || quietAll ? new Unreachable() : unreachable()
  }
  if (!err) err = new ApiError(res.status, '', res.statusText)
  reactToApiError(err)
  if (err.code === 'STARTED_ELSEWHERE') startedElsewhereHandler?.(machine)
  throw err
}

export function reactToApiError(err: ApiError): void {
  if (err.status === 423 && err.code === 'LOCKED') {
    lockedHandler?.()
  } else if (err.status === 401 && err.code === 'UNLOCK_SIGNED_OUT') {
    session.signedIn = false
    session.signedOutNotice = 'tooManyAttempts'
  } else if (err.status === 401 && err.code !== 'WRONG_PASSWORD') {
    session.signedIn = false
    session.signedOutNotice = 'signedOut'
  } else if (err.code === 'NO_PASSWORD') {
    session.passwordSet = false
    session.signedIn = false
  }
}

export class NoAnswer extends Error {}
export class Aborted extends Error {}

/** An XMLHttpRequest, as fetch cannot say how much was sent. */
export function putByXhr(
  m: MachineId,
  path: string,
  body: Blob | string | null,
  {
    onProgress,
    idleMs,
    proxied = false,
  }: { onProgress?: (loaded: number) => void; idleMs?: number; proxied?: boolean } = {},
): { done: Promise<unknown>; abort(): void } {
  const xhr = new XMLHttpRequest()
  let timer: ReturnType<typeof setTimeout> | undefined
  const done = new Promise<unknown>((resolve, reject) => {
    const stopped = () => {
      clearTimeout(timer)
      reject(new NoAnswer())
    }
    const wait = () => {
      if (idleMs === undefined) return
      clearTimeout(timer)
      timer = setTimeout(() => {
        stopped()
        xhr.abort()
      }, idleMs)
    }
    xhr.onload = () => {
      clearTimeout(timer)
      let err: ApiError | null = null
      if (xhr.status >= 200 && xhr.status < 300) {
        try {
          resolve(xhr.status === 204 ? null : JSON.parse(xhr.responseText))
        } catch {
          reject(new ApiError(xhr.status, '', xhr.statusText))
        }
        return
      }
      try {
        err = apiErrorIn(xhr.status, JSON.parse(xhr.responseText))
      } catch {
      }
      if (proxied && !err && (xhr.status === 401 || xhr.status === 403)) {
        return reject(proxySignIn())
      }
      err ??= new ApiError(xhr.status, '', xhr.statusText)
      reactToApiError(err)
      reject(err)
    }
    xhr.onerror = stopped
    xhr.ontimeout = stopped
    xhr.onabort = () => {
      clearTimeout(timer)
      reject(new Aborted())
    }
    xhr.upload.onprogress = (e) => {
      wait()
      onProgress?.(e.loaded)
    }
    wait()
  })
  xhr.open('PUT', machinePath(m, path))
  for (const [name, value] of Object.entries(UPLOAD_HEADERS)) xhr.setRequestHeader(name, value)
  xhr.setRequestHeader('X-Requested-With', 'XMLHttpRequest')
  xhr.send(body)
  return { done, abort: () => xhr.abort() }
}

export async function getAuthState({ quiet = false }: { quiet?: boolean } = {}): Promise<AuthState> {
  const res = await request('GET', '/api/auth/state', undefined, TIMEOUT_MS, { quiet })
  return (await res.json()) as AuthState
}

export async function login(password: string): Promise<void> {
  await request('POST', '/api/auth/login', { password })
}

export async function logout(): Promise<void> {
  await request('POST', '/api/auth/logout')
}

export async function postActivity(): Promise<void> {
  try {
    await request('POST', '/api/activity', undefined, TIMEOUT_MS, { quiet: true })
  } catch {
  }
}

export async function postLock({ keepalive = false }: { keepalive?: boolean } = {}): Promise<boolean> {
  try {
    await request('POST', '/api/lock', undefined, TIMEOUT_MS, { keepalive, quiet: true })
    return true
  } catch {
    return false
  }
}

export async function unlock(password: string): Promise<void> {
  await request('POST', '/api/unlock', { password }, TIMEOUT_MS, { quiet: true })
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
  dir: string | null
  label: string
}

export interface ScanResult {
  clis: FoundCli[]
  candidates: Candidate[]
}

export async function listAgents(m: MachineId = 'local'): Promise<Agent[]> {
  const res = await request('GET', '/api/agents', undefined, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { agents: Agent[] }).agents
}

export async function listAgentsWithDefault(m: MachineId = 'local'): Promise<{
  agents: Agent[]
  defaultAgentId: string | null
}> {
  const res = await request('GET', '/api/agents', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as { agents: Agent[]; defaultAgentId: string | null }
}

export async function setDefaultAgent(id: string | null, m: MachineId = 'local'): Promise<void> {
  await request('PUT', '/api/agents/default', { id }, TIMEOUT_MS, { machine: m })
}

export async function listKinds(m: MachineId = 'local'): Promise<AgentKind[]> {
  const res = await request('GET', '/api/agent-kinds', undefined, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { kinds: AgentKind[] }).kinds
}

export async function scanAgents(m: MachineId = 'local'): Promise<ScanResult> {
  const res = await request('GET', '/api/agents/scan', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as ScanResult
}

export interface DirListing {
  path: string
  parent: string | null
  dirs: string[]
  roots: string[]
}

export async function listDirs(path = '', m: MachineId = 'local'): Promise<DirListing> {
  const res = await request(
    'GET',
    `/api/dirs?path=${encodeURIComponent(path)}`,
    undefined,
    TIMEOUT_MS,
    { machine: m },
  )
  return (await res.json()) as DirListing
}

export async function addAgent(
  kind: string,
  dir: string | null,
  name: string,
  m: MachineId = 'local',
): Promise<Agent> {
  const res = await request('POST', '/api/agents', { kind, dir, name }, TIMEOUT_MS, { machine: m })
  return (await res.json()) as Agent
}

export async function renameAgent(id: string, name: string, m: MachineId = 'local'): Promise<Agent> {
  const path = `/api/agents/${encodeURIComponent(id)}`
  const res = await request('PATCH', path, { name }, TIMEOUT_MS, { machine: m })
  return (await res.json()) as Agent
}

export async function removeAgent(id: string, m: MachineId = 'local'): Promise<void> {
  const path = `/api/agents/${encodeURIComponent(id)}`
  await request('DELETE', path, undefined, LONG_TIMEOUT_MS, { machine: m })
}

export async function getAgentAccount(id: string, m: MachineId = 'local'): Promise<string | null> {
  const path = `/api/agents/${encodeURIComponent(id)}/account`
  const res = await request('GET', path, undefined, SLOW_TIMEOUT_MS, { quiet: true, machine: m })
  const { email } = (await res.json()) as { email?: unknown }
  return typeof email === 'string' ? email : null
}

export type SignInState =
  | 'starting'
  | 'paste_code'
  | 'enter_code'
  | 'checking'
  | 'succeeded'
  | 'cancelled'
  | 'timed_out'
  | 'failed'

export interface AgentSignIn {
  agentId: string
  attempt: string
  state: SignInState
  url: string | null
  code: string | null
  incomplete: boolean
  reason: 'code_not_accepted' | 'no_link' | 'stopped' | null
}

export interface AgentSignIns {
  run: string
  signIns: AgentSignIn[]
}

const signInPath = (id: string) => `/api/agents/${encodeURIComponent(id)}/sign-in`

export async function listSignIns(m: MachineId = 'local'): Promise<AgentSignIns> {
  const res = await request('GET', '/api/agents/sign-ins', undefined, TIMEOUT_MS, {
    quiet: true,
    machine: m,
  })
  return (await res.json()) as AgentSignIns
}

export async function startAgentSignIn(id: string, m: MachineId = 'local'): Promise<AgentSignIn> {
  const res = await request('POST', signInPath(id), {}, TIMEOUT_MS, { apiErrors: true, machine: m })
  return (await res.json()) as AgentSignIn
}

export async function sendSignInCode(
  id: string,
  attempt: string,
  code: string,
  m: MachineId = 'local',
): Promise<void> {
  await request('POST', `${signInPath(id)}/code`, { attempt, code }, TIMEOUT_MS, {
    quiet: true,
    machine: m,
  })
}

export async function cancelAgentSignIn(
  id: string,
  attempt: string,
  m: MachineId = 'local',
): Promise<void> {
  const path = `${signInPath(id)}?attempt=${encodeURIComponent(attempt)}`
  await request('DELETE', path, undefined, TIMEOUT_MS, { quiet: true, machine: m })
}

export type BackgroundKind = 'subagent' | 'shell' | 'monitor' | 'scheduled'

export interface BackgroundItem {
  id: string
  kind: BackgroundKind
  description: string
  startedAt: number | null
  stoppable?: boolean
}

export interface Session {
  id: string
  agentId: string
  agentName: string
  kindName: string
  agentSessionId: string
  cwd: string
  title: string
  updatedAt: number
  state: SessionState
  owner: string | null
  turnRunning: boolean
  returning: boolean
  returnNotes: ReturnNote[]
  background?: BackgroundItem[]
  exitReason: string | null
  resumable: { ok: boolean; reason: string | null }
  agentStatus: AgentStatus
  agentHint: string | null
  attention: 'done' | 'failed' | null
  pinnedAt: number | null
  lastSentAt: number | null
  autoCompact?: number | null
  folder: SessionFolder
  lead: TeamMember | null
  team: Team | null
  report: Reports | null
  unread: Record<string, number>
  asks: Ask[]
  schedule: OpenedBy | null
}

export interface OpenedBy {
  id: string
  name: string
  run: string
}

export interface ReturnNote {
  kind: string
  name: string
  why: string
}

export interface TeamMember {
  session: string
  hub: string
  title: string
  machine: string
}

export interface Team {
  hub: string
  held: boolean
  elsewhere: TeamMember[]
}

export interface Reports {
  no: number
  read: number
}

export interface Ask {
  requestId: string
  to: 'lead' | 'user'
  by: 'lead' | 'hub' | null
  userOnly?: boolean
  note: string | null
  request: Request
  outcome: { label: string | null; by: 'user' | 'lead' | null } | null
}

export type FolderKind = 'main' | 'worktree' | 'plain' | 'unknown'

export interface SessionFolder {
  key: string
  kind: FolderKind
  repo: { key: string; name: string; root: string } | null
  subpath: string | null
  branch: string | null
  head: string | null
  gitError: string | null
  missing: boolean
}

export type SessionState = 'running' | 'waiting' | 'ended'

export type RequestKind = 'permission' | 'question' | 'plan'

export type ToolKind =
  | 'read'
  | 'edit'
  | 'write'
  | 'delete'
  | 'move'
  | 'search'
  | 'execute'
  | 'think'
  | 'fetch'
  | 'switch_mode'
  | 'web_search'
  | 'skill'
  | 'agent'
  | 'todos'
  | 'picture'
  | 'team'
  | 'other'

export interface ToolDiff {
  path: string
  oldText: string | null
  newText: string
}

export type TodoStatus = 'pending' | 'in_progress' | 'completed'

export interface ToolTodos {
  op: 'replace' | 'add' | 'update' | 'remove' | 'read'
  items: { id: string | null; text: string | null; status: TodoStatus | null }[]
}

export interface ToolItem {
  type: 'tool'
  title: string
  ok: boolean | null
  toolCallId?: string
  kind?: ToolKind | null
  target?: string | null
  input?: string | null
  output?: string | null
  diff?: ToolDiff | null
  todos?: ToolTodos | null
  truncated?: boolean
  picture?: { id: string | null; path: string; title: string | null }
}

export interface HubNews {
  event: string
  version?: string
  schedules: boolean
  unanswered: boolean
  idle?: boolean
}

export interface MailPeer {
  session: string
  title: string
  agent: string
  machine: string
}

export type ReportState =
  | { state: 'done' | 'failed' | 'stopped' | 'ended' | 'joined' }
  | { state: 'asks' | 'reminder'; request: Request }
  | { state: 'left'; how: 'moved' | 'removed' }
  | { state: 'answered'; requestId: string; label?: string; by?: 'user' | 'lead' }

export type Report = ReportState & {
  reason?: string
  background?: number
  userSaid?: string[]
}

export interface Mail {
  kind?: 'lead' | 'task' | 'report' | 'hub' | 'schedule'
  hub?: HubNews
  from: MailPeer
  lead?: MailPeer
  report?: Report
  text: string
}

export type Item =
  | {
      type: 'user'
      text: string
      sent?: boolean
      midTurn?: boolean
      pictures?: string[]
      mail?: Mail
      notes?: Mail[]
    }
  | { type: 'assistant'; text: string; messageId?: string }
  | { type: 'thinking'; text: string; messageId?: string }
  | ToolItem
  | {
      type: 'request'
      kind: RequestKind
      title: string
      label: string | null
      by?: 'user' | 'lead'
    }
  | { type: 'notice'; text: string }
  | { type: 'compaction'; trigger: CompactionTrigger; state?: 'pending' | 'failed' }

export interface Choice {
  id: string
  name: string
}

export interface RequestOption {
  id: string
  label: string
}

export interface Question {
  id: string
  text: string
  options: RequestOption[]
  multi: boolean
  own?: boolean
}

export interface Request {
  requestId: string
  kind: RequestKind
  title: string
  body: string | null
  options: RequestOption[]
  questions?: Question[]
}

export type Answer =
  | { optionId: string }
  | { answers: Record<string, string[]>; own?: Record<string, string> }
  | { reply: string }

export interface QueuedPrompt {
  queueId: string
  text: string
  command?: { name: string }
  deferred?: boolean
  pictures?: string[]
  mail?: Mail
  notes?: Mail[]
}

export interface CommandSpec {
  name: string
  args: string
  description: string
  label: string
  noun: string
  cancellable: boolean
  runs: 'agent' | 'web'
}

export type CompactionTrigger = 'manual' | 'auto' | 'hub'

export interface ContextUsage {
  used: number
  size: number
}

export interface ContextParts extends ContextUsage {
  parts: { name: string; tokens: number }[]
}

export interface ItemsView {
  items: Item[]
  unavailable: boolean
  session: Session
  pending: Request[]
  queued: QueuedPrompt[]
  turnRunning: boolean
  seq: number
  model: string | null
  mode: string | null
  models: Choice[] | null
  modes: Choice[] | null
  efforts?: Choice[] | null
  effort?: string | null
  usage?: ContextUsage | null
  sendingNow?: boolean
  canSendNow?: boolean
}

export interface SessionList {
  sessions: Session[]
  seq: number
  run: string
  offline?: boolean
  incompatible?: boolean
}

export interface QuotaWindow {
  id: string
  label: string
  usedBp: number
  resetsAt: number | null
}

export interface QuotaGroup {
  id: string
  label: string | null
  title: string | null
  windows: QuotaWindow[]
}

export interface Quota {
  groups: QuotaGroup[]
}

export type QuotaError =
  | { kind: 'not_signed_in'; hint: string | null }
  | { kind: 'stale' }
  | { kind: 'unavailable'; message: string }

export interface AgentQuota {
  agentId: string
  quota: Quota | null
  updatedAt: number | null
  error: QuotaError | null
  paused?: { until: number; spending: boolean }
}

export interface QuotaList {
  seq: number
  quotas: AgentQuota[]
}

export async function getQuotas(m: MachineId = 'local'): Promise<QuotaList> {
  const res = await request('GET', '/api/quotas', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as QuotaList
}

export async function allowExtraUsage(agentId: string, m: MachineId = 'local'): Promise<void> {
  const path = `/api/quotas/${encodeURIComponent(agentId)}/allow-extra`
  await request('POST', path, {}, TIMEOUT_MS, { machine: m })
}

export interface ExistingSession {
  agentSessionId: string
  title: string
  updatedAt: number | null
  added: boolean
}

export async function listSessions(m: MachineId = 'local'): Promise<SessionList> {
  const res = await request('GET', '/api/sessions', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as SessionList
}

export async function getLaunches(): Promise<string[]> {
  const res = await request('GET', '/api/launches', undefined, TIMEOUT_MS, { quiet: true })
  return ((await res.json()) as { owners: string[] }).owners
}

export async function getItems(
  id: string,
  { quiet = false }: { quiet?: boolean } = {},
  m: MachineId = 'local',
): Promise<ItemsView> {
  const res = await request(
    'GET',
    `/api/sessions/${encodeURIComponent(id)}/items`,
    undefined,
    SLOW_TIMEOUT_MS,
    { quiet, machine: m },
  )
  return (await res.json()) as ItemsView
}

export async function deleteSession(id: string, m: MachineId = 'local'): Promise<void> {
  const path = `/api/sessions/${encodeURIComponent(id)}`
  await request('DELETE', path, undefined, LONG_TIMEOUT_MS, { machine: m })
}

const sessionPath = (id: string, rest: string) => `/api/sessions/${encodeURIComponent(id)}/${rest}`

export async function createSession(
  agentId: string,
  cwd: string,
  text: string,
  m: MachineId = 'local',
): Promise<Session> {
  const body = { agentId, cwd, text }
  const res = await request('POST', '/api/sessions', body, SLOW_TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

export async function sendPrompt(
  id: string,
  text: string,
  m: MachineId = 'local',
  pictures: string[] = [],
): Promise<string> {
  const body = pictures.length > 0 ? { text, pictures } : { text }
  const res = await request('POST', sessionPath(id, 'prompts'), body, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { queueId: string }).queueId
}

export async function getCommands(
  { quiet = false }: { quiet?: boolean } = {},
  m: MachineId = 'local',
): Promise<CommandSpec[]> {
  const res = await request('GET', '/api/commands', undefined, TIMEOUT_MS, { quiet, machine: m })
  return ((await res.json()) as { commands: CommandSpec[] }).commands
}

export async function sendCommand(
  id: string,
  { name, args }: { name: string; args?: string },
  m: MachineId = 'local',
): Promise<string> {
  const body: { name: string; args?: string } = { name }
  if (args !== undefined) body.args = args
  const res = await request('POST', sessionPath(id, 'commands'), body, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { queueId: string }).queueId
}

export async function cancelQueued(id: string, queueId: string, m: MachineId = 'local'): Promise<void> {
  const path = sessionPath(id, `queue/${encodeURIComponent(queueId)}`)
  await request('DELETE', path, undefined, TIMEOUT_MS, { machine: m })
}

export async function sendNow(id: string, m: MachineId = 'local'): Promise<void> {
  await request('POST', sessionPath(id, 'send-now'), {}, SLOW_TIMEOUT_MS, { machine: m })
}

export async function interruptSession(id: string, m: MachineId = 'local'): Promise<void> {
  await request('POST', sessionPath(id, 'interrupt'), {}, TIMEOUT_MS, { machine: m })
}

export async function stopBackgroundTask(
  sessionId: string,
  taskId: string,
  m: MachineId = 'local',
): Promise<void> {
  const path = sessionPath(sessionId, `background/${encodeURIComponent(taskId)}/stop`)
  await request('POST', path, {}, TIMEOUT_MS, { machine: m })
}

export async function setPinned(id: string, pinned: boolean, m: MachineId = 'local'): Promise<Session> {
  const res = await request('PUT', sessionPath(id, 'pin'), { pinned }, TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

export async function renameSession(id: string, title: string, m: MachineId = 'local'): Promise<Session> {
  const res = await request('PUT', sessionPath(id, 'title'), { title }, TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

export async function markSeen(id: string, m: MachineId = 'local'): Promise<void> {
  try {
    await request('POST', sessionPath(id, 'seen'), {}, TIMEOUT_MS, { keepalive: true, machine: m })
  } catch {
  }
}

export async function answerRequest(
  id: string,
  requestId: string,
  answer: Answer,
  m: MachineId = 'local',
): Promise<void> {
  const path = sessionPath(id, `requests/${encodeURIComponent(requestId)}`)
  await request('POST', path, answer, TIMEOUT_MS, { machine: m })
}

export async function setModel(id: string, model: string, m: MachineId = 'local'): Promise<string> {
  const res = await request('PUT', sessionPath(id, 'model'), { model }, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { model: string }).model
}

export async function setMode(id: string, mode: string, m: MachineId = 'local'): Promise<string> {
  const res = await request('PUT', sessionPath(id, 'mode'), { mode }, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { mode: string }).mode
}

export async function setEffort(id: string, effort: string, m: MachineId = 'local'): Promise<string> {
  const res = await request('PUT', sessionPath(id, 'effort'), { effort }, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { effort: string }).effort
}

export async function getContextParts(id: string, m: MachineId = 'local'): Promise<ContextParts | null> {
  const res = await request('GET', sessionPath(id, 'context'), undefined, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { context: ContextParts | null }).context
}

export async function setAutoCompact(
  id: string,
  threshold: number | null,
  m: MachineId = 'local',
): Promise<void> {
  const path = sessionPath(id, 'auto-compact')
  await request('PUT', path, { threshold }, TIMEOUT_MS, { machine: m })
}

const AUTO_COMPACT_PATH = '/api/auto-compact'

export async function getAutoCompactDefault(m: MachineId = 'local'): Promise<number> {
  const res = await request('GET', AUTO_COMPACT_PATH, undefined, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { threshold: number }).threshold
}

export async function setAutoCompactDefault(threshold: number, m: MachineId = 'local'): Promise<void> {
  await request('PUT', AUTO_COMPACT_PATH, { threshold }, TIMEOUT_MS, { machine: m })
}

export async function endSession(id: string, m: MachineId = 'local'): Promise<void> {
  await request('POST', sessionPath(id, 'end'), {}, TIMEOUT_MS, { machine: m })
}

export async function resumeSession(
  id: string,
  m: MachineId = 'local',
  replaces?: string,
): Promise<Session> {
  const body = replaces === undefined ? {} : { replaces }
  const res = await request('POST', sessionPath(id, 'resume'), body, SLOW_TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

export async function takeOver(id: string, m: MachineId = 'local'): Promise<Session> {
  const res = await request('POST', sessionPath(id, 'take-over'), {}, SLOW_TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

export interface SessionPlace {
  machine: MachineId
  id: string
}

export interface TeamFailure {
  session: SessionPlace
  title: string
  message: string
}

async function changeTeam(change: string, body: unknown): Promise<TeamFailure[]> {
  const res = await request('POST', `/api/teams/${change}`, body, TEAM_TIMEOUT_MS)
  return ((await res.json()) as { failed: TeamFailure[] }).failed
}

export const moveSession = (session: SessionPlace, to: SessionPlace | null) =>
  changeTeam('move', { session, to })

export const endTeam = (lead: SessionPlace) => changeTeam('end', { lead })

export const removeTeam = (lead: SessionPlace) => changeTeam('remove', { lead })

export const removeAgentAndWorkers = (machine: MachineId, agent: string) =>
  changeTeam('remove-agent', { machine, agent })

export const takeOverTeam = (session: SessionPlace, resume: boolean) =>
  changeTeam('take-over', resume ? { session, resume } : { session })

export async function listExisting(
  agentId: string,
  cwd: string,
  m: MachineId = 'local',
  session?: string,
): Promise<ExistingSession[]> {
  const hint = session === undefined ? '' : `&session=${encodeURIComponent(session)}`
  const res = await request(
    'GET',
    `/api/agents/${encodeURIComponent(agentId)}/existing-sessions?cwd=${encodeURIComponent(cwd)}${hint}`,
    undefined,
    SLOW_TIMEOUT_MS,
    { machine: m },
  )
  return ((await res.json()) as { sessions: ExistingSession[] }).sessions
}

export interface RecentFolder {
  path: string
  used: number
}

export async function listRecentFolders(
  agentId: string,
  m: MachineId = 'local',
): Promise<RecentFolder[]> {
  const res = await request(
    'GET',
    `/api/agents/${encodeURIComponent(agentId)}/recent-folders`,
    undefined,
    TIMEOUT_MS,
    { quiet: true, machine: m },
  )
  const { folders } = (await res.json()) as { folders: { path: string; used?: unknown }[] }
  return folders.map((f) => ({ path: f.path, used: typeof f.used === 'number' ? f.used : 0 }))
}

export async function importSession(
  agentId: string,
  agentSessionId: string,
  cwd: string,
  m: MachineId = 'local',
  session?: string,
): Promise<Session> {
  const res = await request(
    'POST',
    '/api/sessions/import',
    { agentId, agentSessionId, cwd, session },
    SLOW_TIMEOUT_MS,
    { machine: m },
  )
  return (await res.json()) as Session
}

export async function getPicture(id: string, m: MachineId = 'local'): Promise<'present' | 'expired'> {
  return isKept(`/api/pictures/${encodeURIComponent(id)}`, m)
}

export async function getViewPass(path: string): Promise<string> {
  const res = await request('POST', '/api/view-pass', { path }, TIMEOUT_MS, {
    quiet: true,
    apiErrors: true,
  })
  return ((await res.json()) as { pass: string }).pass
}

export const sentPicturePath = (id: string) => `/api/attachments/${encodeURIComponent(id)}`

export async function getSentPicture(
  id: string,
  m: MachineId = 'local',
): Promise<'present' | 'expired'> {
  return isKept(sentPicturePath(id), m)
}

async function isKept(path: string, m: MachineId): Promise<'present' | 'expired'> {
  try {
    await request('GET', path, undefined, TIMEOUT_MS, { quiet: true, machine: m })
    return 'present'
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return 'expired'
    throw e
  }
}

export type MachineState = 'connected' | 'connecting' | 'offline'

export interface MachineWarning {
  kind: 'linger' | 'session_bound' | 'unofficial' | 'unchecked'
  user?: string
}

export interface MachineView {
  id: string
  name: string
  target: string
  os: 'linux' | 'windows'
  state: MachineState
  reason: string | null
  actions: string[]
  warnings: MachineWarning[]
  compatible: boolean
  remoteVersion: string | null
  remoteApi: number | null
  features?: string[]
  heldBuild?: string
  script?: 'set' | 'running' | 'failed' | null
}

export interface HubInfo {
  api: number
  version: string
  pid: number
  os?: 'linux' | 'windows'
  features?: string[]
  hubId?: string
}

export async function getHubInfo({ quiet = false }: { quiet?: boolean } = {}): Promise<HubInfo> {
  const res = await request('GET', '/api/hub', undefined, TIMEOUT_MS, { quiet })
  return (await res.json()) as HubInfo
}

export interface StillWorking {
  id: string
  title: string
  agent: string
  needsYou: boolean
  turn: boolean
  background: number
}

export interface UpdateWait {
  status: 'waiting'
  to: string
  for: MachineId | null
  sessions: StillWorking[]
}

export type UpdateResult =
  | { status: 'running'; phase?: 'preparing' | 'installing' }
  | UpdateWait
  | { status: 'canceled' }
  | { status: 'done'; from: string | null; to: string }
  | { status: 'up_to_date'; version: string }
  | {
      status: 'failed'
      step: string | null
      message: string
      log: string | null
      kept: string | null
      rollbackFailed: boolean
    }

export interface UpdateBatch {
  id: string
  local: boolean
  machines: MachineId[]
  started: boolean
}

export interface MachineUpdateInfo {
  update: UpdateResult | null
  hasUpdate: boolean
  newerThanLocal: boolean
}

export interface LocalHub {
  version: string
  api: number
  update: UpdateResult | null
  hasUpdate: boolean
}

export interface MachineList {
  machines: (MachineView & MachineUpdateInfo)[]
  configHosts: string[]
  latest: string | null
  local: LocalHub
  batch: UpdateBatch | null
}

export async function listMachines(): Promise<MachineList> {
  const res = await request('GET', '/api/machines')
  return (await res.json()) as MachineList
}

export async function startUpdate(body: {
  local: boolean
  machines: MachineId[]
}): Promise<{ local: boolean; machines: MachineId[] }> {
  const res = await request('POST', '/api/update', body)
  return (await res.json()) as { local: boolean; machines: MachineId[] }
}

export async function updateNow(machine: MachineId): Promise<void> {
  await request('POST', '/api/update/now', { machine }, SLOW_TIMEOUT_MS)
}

export async function cancelUpdate(machine: MachineId): Promise<void> {
  await request('POST', '/api/update/cancel', { machine }, SLOW_TIMEOUT_MS)
}

export async function checkForUpdate(): Promise<void> {
  await request('POST', '/api/update/check', undefined, SLOW_TIMEOUT_MS, { quiet: true })
}

const machineAt = (id: string, rest = '') => `/api/machines/${encodeURIComponent(id)}${rest}`

export async function renameMachine(id: string, name: string): Promise<MachineView> {
  const res = await request('PATCH', machineAt(id), { name })
  return (await res.json()) as MachineView
}

export async function removeMachine(id: string): Promise<void> {
  await request('DELETE', machineAt(id))
}

export async function connectMachine(id: string, password?: string): Promise<void> {
  await request('POST', machineAt(id, '/connect'), password === undefined ? {} : { password })
}

export interface ConnectScript {
  script: string | null
  error: string | null
}

export async function getConnectScript(id: string): Promise<ConnectScript> {
  const res = await request('GET', machineAt(id, '/script'))
  return (await res.json()) as ConnectScript
}

export async function setConnectScript(id: string, script: string): Promise<ConnectScript> {
  const res = await request('PUT', machineAt(id, '/script'), { script })
  return (await res.json()) as ConnectScript
}

export interface HostKeyProbe {
  probe: string
  fingerprint: string
  keyType: string
}

export async function probeHostKey(id: string): Promise<HostKeyProbe> {
  const res = await request('POST', machineAt(id, '/host-key/probe'), {}, SLOW_TIMEOUT_MS)
  return (await res.json()) as HostKeyProbe
}

export async function acceptHostKey(id: string, probe: string): Promise<void> {
  await request('POST', machineAt(id, '/host-key'), { probe })
}

export async function trustBuild(id: string, build: string): Promise<void> {
  await request('POST', machineAt(id, '/trust-build'), { build })
}

export interface TargetProbe {
  probe: string
  resolved: { host: string; port: number; user: string }
  keyType: string
  fingerprint: string
  keyWorks: boolean
  suggestedName: string
}

export async function probeTarget(target: string): Promise<TargetProbe> {
  const res = await request('POST', '/api/machines/probe', { target }, SLOW_TIMEOUT_MS)
  return (await res.json()) as TargetProbe
}

export async function addMachine(
  probe: string,
  name: string,
  password?: string,
): Promise<{ job: string }> {
  const body = password === undefined ? { probe, name } : { probe, name, password }
  const res = await request('POST', '/api/machines', body)
  return (await res.json()) as { job: string }
}

export async function cancelAddJob(job: string): Promise<void> {
  await request('DELETE', `/api/machines/jobs/${encodeURIComponent(job)}`)
}

export async function redeployMachine(id: string): Promise<{ job: string }> {
  const res = await request('POST', machineAt(id, '/redeploy'), {})
  return (await res.json()) as { job: string }
}

export interface RegisterOptions {
  challenge: string
  rp: { id: string; name: string }
  user: { id: string; name: string; displayName: string }
  pubKeyCredParams: { type: 'public-key'; alg: number }[]
  authenticatorSelection?: {
    residentKey?: ResidentKeyRequirement
    userVerification?: UserVerificationRequirement
    authenticatorAttachment?: AuthenticatorAttachment
  }
  attestation?: AttestationConveyancePreference
  timeout?: number
}

export interface UnlockOptions {
  challenge: string
  rpId: string
  allowCredentials: { type: 'public-key'; id: string }[]
  userVerification?: UserVerificationRequirement
  timeout?: number
}

export interface RegisterCredential {
  id: string
  rawId: string
  type: 'public-key'
  response: { clientDataJSON: string; attestationObject: string }
}

export interface AssertionCredential {
  id: string
  rawId: string
  type: 'public-key'
  response: {
    clientDataJSON: string
    authenticatorData: string
    signature: string
    userHandle: string | null
  }
}

export async function registerOptions(password?: string): Promise<RegisterOptions> {
  const body = password === undefined ? {} : { password }
  const res = await request('POST', '/api/passkey/register/options', body)
  return ((await res.json()) as { publicKey: RegisterOptions }).publicKey
}

export async function registerPasskey(body: { credential: RegisterCredential }): Promise<void> {
  await request('POST', '/api/passkey/register', body)
}

export async function unlockOptions(): Promise<UnlockOptions> {
  const res = await request('POST', '/api/unlock/passkey/options', undefined, TIMEOUT_MS, {
    quiet: true,
  })
  return ((await res.json()) as { publicKey: UnlockOptions }).publicKey
}

export async function unlockWithPasskey(body: { credential: AssertionCredential }): Promise<void> {
  await request('POST', '/api/unlock/passkey', body, TIMEOUT_MS, { quiet: true })
}

export interface Device {
  id: string
  name: string
  thisDevice: boolean
  state: 'in_use' | 'locked'
  lastUsedAt: number | null
  passkey: boolean
  notifications?: boolean
}

export async function listDevices(): Promise<Device[]> {
  const res = await request('GET', '/api/devices', undefined, TIMEOUT_MS, { quiet: true })
  return ((await res.json()) as { devices: Device[] }).devices
}

export async function renameDevice(id: string, name: string): Promise<Device> {
  const path = `/api/devices/${encodeURIComponent(id)}`
  const res = await request('PATCH', path, { name }, TIMEOUT_MS, { quiet: true })
  return (await res.json()) as Device
}

export async function removeDevice(id: string): Promise<void> {
  const path = `/api/devices/${encodeURIComponent(id)}`
  await request('DELETE', path, undefined, TIMEOUT_MS, { quiet: true })
}

export async function getPushKey(): Promise<string> {
  const res = await request('GET', '/api/push/key', undefined, TIMEOUT_MS, { quiet: true })
  return ((await res.json()) as { publicKey: string }).publicKey
}

export async function putPushSubscription(sub: PushSubscriptionJSON, test: boolean): Promise<void> {
  await request('PUT', '/api/push/subscription', { ...sub, test }, SLOW_TIMEOUT_MS, { quiet: true })
}

export async function deletePushSubscription(): Promise<void> {
  await request('DELETE', '/api/push/subscription', undefined, TIMEOUT_MS, { quiet: true })
}

export type TerminalEndReason = 'exit' | 'hub-stopped'

export interface Terminal {
  id: string
  name: string
  shell: string
  cwd: string
  folder: SessionFolder
  state: 'running' | 'ended'
  busy: boolean
  endReason: TerminalEndReason | null
  owner: string | null
  createdAt: number
  lastTypedAt: number | null
  pinnedAt: number | null
}

export interface TerminalOptions {
  shells: { id: string; name: string }[]
  lastShell: string | null
  folders: { path: string; used: number }[]
}

const terminalAt = (id: string, rest = '') => `/api/terminals/${encodeURIComponent(id)}${rest}`

const askTerminals = (
  m: MachineId,
  method: string,
  path: string,
  body?: unknown,
  timeoutMs = TIMEOUT_MS,
) => request(method, path, body, timeoutMs, { machine: m, apiErrors: true })

export async function listTerminals(
  m: MachineId,
): Promise<{ terminals: Terminal[]; offline?: boolean; incompatible?: boolean }> {
  return (await askTerminals(m, 'GET', '/api/terminals')).json()
}

export async function terminalOptions(m: MachineId): Promise<TerminalOptions> {
  return (await askTerminals(m, 'GET', '/api/terminals/options')).json()
}

export async function createTerminal(m: MachineId, shell: string, cwd: string): Promise<Terminal> {
  return (await askTerminals(m, 'POST', '/api/terminals', { shell, cwd }, SLOW_TIMEOUT_MS)).json()
}

export async function changeTerminal(
  m: MachineId,
  id: string,
  change: { name: string } | { pinned: boolean },
): Promise<Terminal> {
  return (await askTerminals(m, 'PATCH', terminalAt(id), change)).json()
}

export async function restartTerminal(m: MachineId, id: string): Promise<Terminal> {
  return (await askTerminals(m, 'POST', terminalAt(id, '/start'), {}, SLOW_TIMEOUT_MS)).json()
}

export async function takeOverTerminal(m: MachineId, id: string): Promise<Terminal> {
  return (await askTerminals(m, 'POST', terminalAt(id, '/take-over'), {}, SLOW_TIMEOUT_MS)).json()
}

export async function deleteTerminal(m: MachineId, id: string, force: boolean): Promise<void> {
  const path = terminalAt(id, force ? '?force=1' : '')
  await askTerminals(m, 'DELETE', path, undefined, SLOW_TIMEOUT_MS)
}

export function terminalSocketUrl(m: MachineId, id: string): string {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${scheme}//${location.host}${machinePath(m, terminalAt(id, '/socket'))}`
}

export type ScheduleNow = 'script' | 'quota' | 'update' | 'offline'

export interface ScheduleCheck {
  at: number
  state: 'nothing' | 'work' | 'failed'
  why: string | null
}

export interface ScheduleRun {
  at: number
  late: boolean
  state: 'started' | 'done' | 'nothing' | 'failed' | 'not_run'
  why: string | null
  session: string | null
}

export interface Schedule {
  id: string
  name: string
  task: string
  cron: string | null
  at: string | null
  nextAt: number | null
  machine: MachineId
  machineName: string
  session: string | null
  cwd: string | null
  agentId: string | null
  agentName: string | null
  model: string | null
  script: string[] | null
  scriptMinutes: number
  paused: { why: string | null } | null
  now: ScheduleNow | null
  lastCheck: ScheduleCheck | null
  lastRun: ScheduleRun | null
}

export interface ScheduleList {
  schedules: Schedule[]
  seq: number
}

export type ScheduleButton = 'run' | 'pause' | 'resume'

const SCHEDULE_ASK = { quiet: true, apiErrors: true }

const scheduleAt = (id: string, rest = '') => `/api/schedules/${encodeURIComponent(id)}${rest}`

export async function listSchedules(): Promise<ScheduleList> {
  const res = await request('GET', '/api/schedules', undefined, TIMEOUT_MS, SCHEDULE_ASK)
  return (await res.json()) as ScheduleList
}

export async function pressSchedule(id: string, button: ScheduleButton): Promise<Schedule> {
  const res = await request('POST', scheduleAt(id, `/${button}`), {}, TIMEOUT_MS, SCHEDULE_ASK)
  return (await res.json()) as Schedule
}

export async function deleteSchedule(id: string): Promise<void> {
  await request('DELETE', scheduleAt(id), undefined, TIMEOUT_MS, SCHEDULE_ASK)
}
