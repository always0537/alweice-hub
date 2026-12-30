// Calls to the core's API. Every failure ends up in one of three places:
// - the core cannot be reached, does not answer in time, or answers 5xx → the whole app shows
//   "Can't reach" with Retry; a read in the background can ask (`quiet`) for just the error
//   (`Unreachable`) instead;
// - something the core depends on failed (an agent CLI, another machine, the push service) → 424
//   with an error body, an ApiError like any other 4xx. Not 502 or 504: a proxy in front of the
//   core (Cloudflare Tunnel, for example) puts its own page in place of the body of those;
// - a 502 (an older Hub's 424) or 503 with an error body, or any answer with one for a call that
//   asks (`apiErrors`, the file changes of PRD-38) → an ApiError too;
// - 401 other than a wrong password → signed out, back to /login with a notice (its own one
//   after too many wrong passwords on the lock screen);
// - 423 LOCKED (this device is locked) → the handler registered with `onLocked` is told (the page
//   shows the lock screen), then an ApiError as in the last case;
// - 409 STARTED_ELSEWHERE (another Hub took the conversation over, PRD-57) → the handler
//   registered with `onStartedElsewhere` is told, then an ApiError as in the last case;
// - a redirect, or a 401 or 403 without the core's error body → a sign-in proxy in front of the
//   core (Cloudflare Access, for example) wants the browser to sign in again: the page loads
//   again so the browser can follow it there (see `proxySignIn`);
// - anything else → an ApiError whose message (written by the core) the caller shows.
//
// A call can go to another machine (PRD-33): the local core forwards `/api/machines/<id>/api/…`
// to that machine's Hub. Such a call never makes the whole app "Can't reach": failing to reach
// it, a timeout or any 5xx is an ApiError (`MACHINE_UNREACHABLE` when the answer has no error
// body), since only that machine is gone. Sign-in and lock answers still come from the local core
// (a remote 401 never reaches the browser), so they are handled as above. The calls that the core
// does not forward (signing in, locking, devices, passkeys, pushes) take no machine.

import { session } from './session'
import { texts } from './texts'

/** A machine the Hub manages: `'local'` for the one it runs on, otherwise its id. */
export type MachineId = 'local' | (string & {})

/**
 * `path` (starting with `/api`) as asked of machine `m`:
 * the core forwards `/api/machines/<id>/api/…`.
 */
export function machinePath(m: MachineId, path: string): string {
  if (m === 'local') return path
  return `/api/machines/${encodeURIComponent(m)}${path}`
}

/** The API version this web app was built for; `GET /api/auth/state` must report the same. */
export const API_VERSION = 2

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    /** What the error is about, when the core names it: for `UNENCODABLE`, the character. */
    readonly detail?: string,
  ) {
    super(message)
  }
}

/** The core could not be reached, or failed (5xx). Already shown by the app. */
export class Unreachable extends Error {}

/** Why a request failed, to show. */
export const reasonOf = (e: unknown) =>
  e instanceof ApiError ? e.message || texts.httpStatus(e.status) : texts.unreachable

/** Whether a request that failed was answered; else nobody knows what became of it. */
export const isAnswered = (e: unknown) =>
  e instanceof ApiError && e.code !== 'MACHINE_UNREACHABLE'

/** This browser as the core knows it (`GET /api/auth/state`'s `device`). */
export interface DeviceInfo {
  id: string
  name: string
  /** Whether a passkey is registered for it. */
  passkey: boolean
  /** Whether a passkey can be used at this address, or what is missing. */
  passkeyAvailable: 'yes' | 'needs_https' | 'use_localhost' | 'needs_hostname'
  /** Whether a passkey may still be set up without the password. */
  passkeySetupFree: boolean
}

export interface AuthState {
  api: number
  passwordSet: boolean
  signedIn: boolean
  /** Whether this device is locked; `null` when not signed in. */
  locked: boolean | null
  /** How long without use locks a device, in seconds. */
  lockAfterSecs: number
  /** `null` when not signed in. */
  device: DeviceInfo | null
}

let lockedHandler: (() => void) | null = null

/**
 * Who is told when the core answers 423 LOCKED: lock.ts, which this module cannot import (lock.ts
 * uses it). Replaces the handler registered before.
 */
export function onLocked(handler: () => void): void {
  lockedHandler = handler
}

let startedElsewhereHandler: ((m: MachineId) => void) | null = null

/**
 * Who is told when a call about a conversation of machine `m` is refused as it is another Hub's:
 * sessions.ts, which this module cannot import. Replaces the handler registered before.
 */
export function onStartedElsewhere(handler: (m: MachineId) => void): void {
  startedElsewhereHandler = handler
}

/** The core's error in `body`, `{"error":{"code","message"}}`, or `null` when it is none. */
function apiErrorIn(status: number, body: any): ApiError | null {
  const { code, message, detail } = body?.error ?? {}
  if (typeof code !== 'string' || typeof message !== 'string') return null
  return new ApiError(status, code, message, typeof detail === 'string' ? detail : undefined)
}

async function errorBody(res: Response): Promise<ApiError | null> {
  try {
    return apiErrorIn(res.status, await res.json())
  } catch {
    return null
  }
}

/** How long a request may take before the core counts as unreachable. */
export const TIMEOUT_MS = 10_000
/** For calls that wait for an agent CLI, which the core gives up on after 30 seconds. */
export const SLOW_TIMEOUT_MS = 40_000
/**
 * For removing a session or an agent: the core waits for a session that is starting (up to 30
 * seconds), then ends it (up to 10 more), before taking it off.
 */
export const LONG_TIMEOUT_MS = 60_000

/** Another machine could not be reached through the core, or failed without saying why. */
function machineUnreachable(status: number): ApiError {
  return new ApiError(status, 'MACHINE_UNREACHABLE', texts.machineUnreachable)
}

let quietAll = false

/**
 * While on, every request is `quiet`: this computer's core stops while its Hub updates, and the
 * page waits for the new one instead of showing "Can't reach" (PRD-35).
 */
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

/** How long after loading the page for a sign-in proxy it is not loaded again by itself. */
export const PROXY_RELOAD_GAP_MS = 30_000
const PROXY_RELOAD_KEY = 'alweice-hub.proxy-reload-at'

/**
 * A sign-in proxy whose sign-in expired sends requests to its own sign-in page, on another
 * origin: fetch cannot go there, only loading the page can. Should the proxy turn the page away
 * again right after, loading it once more would loop; the page then waits for its Reload button.
 */
function proxySignIn(): Unreachable {
  session.phase = 'proxySignIn'
  let last = 0
  try {
    last = Number(sessionStorage.getItem(PROXY_RELOAD_KEY)) || 0
  } catch {
    // Without storage the page is loaded again every time.
  }
  if (Date.now() - last >= PROXY_RELOAD_GAP_MS) reloadForProxy()
  return new Unreachable()
}

/** Loads the page again for the sign-in proxy (the Reload button too). */
export function reloadForProxy(): void {
  try {
    sessionStorage.setItem(PROXY_RELOAD_KEY, String(Date.now()))
  } catch {
    // Loaded again all the same.
  }
  page.reload()
}

const UPLOAD_HEADERS = {
  'Content-Type': 'application/octet-stream',
  'X-Alweice-Upload': '1',
}

/**
 * One API call. Non-GET requests always carry `Content-Type: application/json`, also without a
 * body: the core refuses anything else. No answer within `timeoutMs` counts as unreachable.
 * `keepalive`: the request goes on when the page unloads (closed, or left for another page).
 * `quiet`: failing to reach the core, a timeout or a 5xx only throws `Unreachable`; the app does
 * not show "Can't reach". `machine`: which machine is asked (`path` is then forwarded to it).
 * `apiErrors`: an answer of any status with the core's error body is an ApiError, also a 5xx of
 * this machine (a rename that failed, a full disk: the reason is shown, not "Can't reach").
 * `noTimeout`: `timeoutMs` is not used and the call waits as long as the core takes (planning a
 * transfer walks every file). A huge `timeoutMs` would not do: browsers fire a timer longer than
 * 2³¹−1 ms at once. `raw`: `body` is a string and goes as it is, as an upload does: the core
 * takes a body that is not `application/json` only with `X-Alweice-Upload` (its CSRF check).
 */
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
  // The core never redirects. `X-Requested-With` asks Cloudflare Access for a 401 instead of a
  // redirect when its sign-in expired.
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
    // The body is read under the same deadline: a core can stall after the headers.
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

/**
 * What the page does about an error answer before the caller sees it: 423 LOCKED locks the page,
 * a 401 (but a wrong password) signs out, `NO_PASSWORD` goes to setting one. For answers not read
 * through `request` (an upload's XMLHttpRequest).
 */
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

/** An XMLHttpRequest that ended without an answer: the connection failed, or it took too long. */
export class NoAnswer extends Error {}
/** An XMLHttpRequest stopped by its `abort`. */
export class Aborted extends Error {}

/**
 * PUTs `body` to `path` of machine `m` as an upload; `done` gives the answer's JSON, `null` for
 * a 204. For what `request` cannot do: say how much was sent (`onProgress`), and wait for as long as something
 * goes on. `idleMs`: that long without upload progress, or without an answer once all is sent,
 * is `NoAnswer`; without it nothing limits the time. An error answer is an ApiError, after
 * `reactToApiError`. `proxied`: an answer of a sign-in proxy is dealt with as `request` does.
 */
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
        // First: `abort` below would count as the caller's.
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
        // No error body: the status says what is known.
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

/** `quiet`: failing to reach the core only throws `Unreachable` (for the lock screen's reads). */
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

/**
 * Tells the core this browser was used. Quiet, and a failure is dropped, not sent again (a 423
 * still locks the page, through `onLocked`).
 */
export async function postActivity(): Promise<void> {
  try {
    await request('POST', '/api/activity', undefined, TIMEOUT_MS, { quiet: true })
  } catch {
    // The next use reports again.
  }
}

/**
 * Locks this device in the core too. Quiet, and a failure only answers `false` (the caller may
 * send it again): the core also locks on its own once the browser stops reporting. `keepalive`
 * for a page going to the background.
 */
export async function postLock({ keepalive = false }: { keepalive?: boolean } = {}): Promise<boolean> {
  try {
    await request('POST', '/api/lock', undefined, TIMEOUT_MS, { keepalive, quiet: true })
    return true
  } catch {
    return false
  }
}

/**
 * Unlocks this device with the password. Quiet: the lock screen shows a core it cannot reach
 * itself. A wrong password is an ApiError with the core's message (with the attempts left); the
 * fifth signs out (`UNLOCK_SIGNED_OUT`, handled by `request`).
 */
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

export async function listAgents(m: MachineId = 'local'): Promise<Agent[]> {
  const res = await request('GET', '/api/agents', undefined, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { agents: Agent[] }).agents
}

/** The agents, and the one New conversation picks first (`null`: none set). */
export async function listAgentsWithDefault(m: MachineId = 'local'): Promise<{
  agents: Agent[]
  defaultAgentId: string | null
}> {
  const res = await request('GET', '/api/agents', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as { agents: Agent[]; defaultAgentId: string | null }
}

/** Makes `id` the default agent, or sets none with `null`. */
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

/** A folder's subfolders, for picking a folder (the core lists them; a browser can't). */
export interface DirListing {
  path: string
  parent: string | null
  dirs: string[]
  roots: string[]
}

/** Lists the subfolders of `path` (the home folder when it's empty). */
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

/**
 * The e-mail of the account an agent is signed in with; `null` when the core reads none. Quiet:
 * a failure only throws, and the caller decides what it means.
 */
export async function getAgentAccount(id: string, m: MachineId = 'local'): Promise<string | null> {
  const path = `/api/agents/${encodeURIComponent(id)}/account`
  const res = await request('GET', path, undefined, SLOW_TIMEOUT_MS, { quiet: true, machine: m })
  const { email } = (await res.json()) as { email?: unknown }
  return typeof email === 'string' ? email : null
}

/** Where a sign-in to an agent's account is (PRD-45). */
export type SignInState =
  | 'starting'
  | 'paste_code'
  | 'enter_code'
  | 'checking'
  | 'succeeded'
  | 'cancelled'
  | 'timed_out'
  | 'failed'

/** One sign-in to an agent's account; `attempt` tells it from the agent's other ones. */
export interface AgentSignIn {
  agentId: string
  attempt: string
  state: SignInState
  /** The sign-in page, while the user has something to do there. */
  url: string | null
  /** What to enter on that page (`enter_code`). */
  code: string | null
  /** The code pasted last was not a whole one (`paste_code`). */
  incomplete: boolean
  /** Why it `failed`. */
  reason: 'code_not_accepted' | 'no_link' | 'stopped' | null
}

/** The sign-ins a core still keeps; `run` is the core's run, as `hello` names it. */
export interface AgentSignIns {
  run: string
  signIns: AgentSignIn[]
}

const signInPath = (id: string) => `/api/agents/${encodeURIComponent(id)}/sign-in`

/** Quiet: asked every second, so one missed answer is no "Can't reach". */
export async function listSignIns(m: MachineId = 'local'): Promise<AgentSignIns> {
  const res = await request('GET', '/api/agents/sign-ins', undefined, TIMEOUT_MS, {
    quiet: true,
    machine: m,
  })
  return (await res.json()) as AgentSignIns
}

/** Starts a sign-in, or gives the agent's one that goes on. */
export async function startAgentSignIn(id: string, m: MachineId = 'local'): Promise<AgentSignIn> {
  const res = await request('POST', signInPath(id), {}, TIMEOUT_MS, { apiErrors: true, machine: m })
  return (await res.json()) as AgentSignIn
}

/** Quiet, as is cancelling: the page keeps the step and what was typed, and asks on. */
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

/** What kind of background work an item is. */
export type BackgroundKind = 'subagent' | 'shell' | 'monitor' | 'scheduled'

/** One piece of work still running in the background of a live session. */
export interface BackgroundItem {
  id: string
  kind: BackgroundKind
  /** May be empty. */
  description: string
  /** Unix milliseconds; `null` when unknown. */
  startedAt: number | null
  /** The agent can stop it (PRD-20); missing from an older core, which counts as no. */
  stoppable?: boolean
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
  /** Whether its agent's CLI runs (`waiting`: and waits for an answer). */
  state: SessionState
  /**
   * The Hub that started it or took it over last (PRD-57): `'self'` is the one of the machine it
   * runs on, another is named by a SHA-256. `null` once it ended. `isOwn` (sessions.ts) reads it.
   */
  owner: string | null
  /**
   * Whether a turn is under way; only ever true while `state` is `running` or `waiting`. An older
   * core does not send it, and the web app then takes it as `false`.
   */
  turnRunning: boolean
  /**
   * The work running in the background, as its agent last reported it; empty when none, when it
   * is not running, and missing from an older core. Read it as `s.background ?? []`: not every
   * copy on the list goes through `filled`.
   */
  background?: BackgroundItem[]
  /** Why the CLI ended by itself in this run of the core; `null` otherwise. */
  exitReason: string | null
  /** Whether it could be resumed now, and why not. */
  resumable: { ok: boolean; reason: string | null }
  agentStatus: AgentStatus
  /** What to do about `agentStatus`; `null` when it is `ok`. */
  agentHint: string | null
  /**
   * A result not seen yet: `failed` wins over `done`. `null` when there is none, and when an
   * older core does not send it. Changes only through `session.patch`.
   */
  attention: 'done' | 'failed' | null
  /**
   * When it was pinned, in unix seconds; `null` when it is not pinned, and when an older core
   * does not send it. Changes only through `session.patch`.
   */
  pinnedAt: number | null
  /**
   * When a prompt sent from Hub last reached the agent, in unix seconds; `null` when none did,
   * and when an older core does not send it. Changes only through `session.patch`.
   */
  lastSentAt: number | null
  /**
   * What git says about its working folder. An older core does not send it; the web app then
   * takes `key` as `cwd`, `kind` as `unknown`, `missing` as `false` and the rest as `null`.
   * Changes only through `session.patch`.
   */
  folder: SessionFolder
}

/** What a working folder is: a repo's main checkout, a worktree, not in git, or not known yet. */
export type FolderKind = 'main' | 'worktree' | 'plain' | 'unknown'

/** A session's working folder as git sees it. */
export interface SessionFolder {
  /** The folder as the core compares folders; the web app uses it as is. */
  key: string
  /** The last kind known; `unknown` until it was told once. */
  kind: FolderKind
  /**
   * The repo, for `main` and `worktree`: `key` is the same for a main checkout and its
   * worktrees, `name` is the repo's name, `root` the main checkout's path.
   */
  repo: { key: string; name: string; root: string } | null
  /** Where `cwd` is inside the working tree (`/`-separated, e.g. `web`); `null` at its root. */
  subpath: string | null
  /** The branch checked out; `null` when HEAD is detached. */
  branch: string | null
  /** The commit (7 characters) when HEAD is detached; `null` otherwise. */
  head: string | null
  /** Why git could not be read last time; the other fields are then the last ones known. */
  gitError: string | null
  /** Whether `cwd` is no longer a folder. */
  missing: boolean
}

export type SessionState = 'running' | 'waiting' | 'ended'

export type RequestKind = 'permission' | 'question' | 'plan'

/** What a tool call does; the web app picks a tool card's icon and verb by it. */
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
  | 'other'

/** A file edit: the text before (`null` for a new file) and after. */
export interface ToolDiff {
  path: string
  oldText: string | null
  newText: string
}

/** Where a to-do is. */
export type TodoStatus = 'pending' | 'in_progress' | 'completed'

/**
 * The to-do list a to-do tool reads or changes: `replace` the whole list, `add`, `update` (only
 * the fields given; the others `null`), `remove`, or `read` (nothing changes, `items` empty).
 */
export interface ToolTodos {
  op: 'replace' | 'add' | 'update' | 'remove' | 'read'
  items: { id: string | null; text: string | null; status: TodoStatus | null }[]
}

/**
 * A tool call and its result (`ok` is `null` until there is one). The other fields come from a
 * newer core and may be missing (taken as `null` and `false`): `input` is the call's input as
 * indented JSON (`null` when there is a `diff`); `todos` is the to-do change of a to-do tool
 * (`null` for any other tool, and when an older core did not send it); `truncated` says
 * something was cut short.
 */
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
  /**
   * The picture the Hub's picture tool shows (PRD-24 I8); only a picture card has it: `path` and
   * `title` from the call, `id` from the result (`null` until a result showed the picture).
   */
  picture?: { id: string | null; path: string; title: string | null }
}

/** A message another session sent (PRD-57): from which one, and its text as that one wrote it. */
export interface Mail {
  from: {
    session: string
    /** Empty for a session without a title. */
    title: string
    /** The name the user gave the agent. */
    agent: string
    machine: string
  }
  text: string
}

/** One entry of a conversation. */
export type Item =
  /**
   * `sent: false` when the prompt never reached the agent; `midTurn: true` when the agent read it
   * while it worked, in the turn already running (PRD-49). `pictures`: the ids of those sent with
   * it (PRD-51); missing when there are none. `mail`: only when another session sent it, not the
   * user; `text` is then the mail's.
   */
  | { type: 'user'; text: string; sent?: boolean; midTurn?: boolean; pictures?: string[]; mail?: Mail }
  | { type: 'assistant'; text: string; messageId?: string }
  /** The agent's thinking, the pieces in a row joined; only a live conversation has it. */
  | { type: 'thinking'; text: string; messageId?: string }
  | ToolItem
  /** A request that ended: `label` is the answer picked, `null` when it was cancelled. */
  | { type: 'request'; kind: RequestKind; title: string; label: string | null }
  | { type: 'notice'; text: string }
  /**
   * A compaction of the conversation (PRD-21): one that succeeded has no `state`; `pending` has
   * not ended yet; `failed` did not succeed or was stopped, and is not shown.
   */
  | { type: 'compaction'; trigger: 'manual' | 'auto'; state?: 'pending' | 'failed' }

/** A model or a mode an agent offers. */
export interface Choice {
  id: string
  name: string
}

export interface RequestOption {
  id: string
  label: string
}

/** One question of a `question` request; `multi` allows more than one option. */
export interface Question {
  id: string
  text: string
  options: RequestOption[]
  multi: boolean
  /** It takes an answer in the user's own words; missing otherwise. */
  own?: boolean
}

/** What the agent waits for an answer to. `questions` only for `question` (then `options` is empty). */
export interface Request {
  requestId: string
  kind: RequestKind
  title: string
  /** The plan, as plain text; `null` for other kinds. */
  body: string | null
  options: RequestOption[]
  questions?: Question[]
}

/**
 * The answer to a request: one option; the options picked per question id, with what was typed
 * for some; or a message, which refuses the request.
 */
export type Answer =
  | { optionId: string }
  | { answers: Record<string, string[]>; own?: Record<string, string> }
  | { reply: string }

/** A prompt the agent has not read yet, or a Hub command waiting for the turn before it to end. */
export interface QueuedPrompt {
  queueId: string
  text: string
  /** Only for a Hub command (PRD-21): which one. */
  command?: { name: string }
  /** The agent reads it only with the next message (PRD-49); missing otherwise. */
  deferred?: boolean
  /** The ids of its pictures (PRD-51); missing when there are none. */
  pictures?: string[]
  /** Only when another session sent it (PRD-57). */
  mail?: Mail
}

/**
 * One of the Hub's commands, as `GET /api/commands` lists them. `description`, `label` and
 * `noun` are English data the core gives (ADR-21-1: the list is defined once, in the core), so
 * they are not in `texts.ts`.
 */
export interface CommandSpec {
  /** For example `compact`. */
  name: string
  /** How its arguments read, for example `[instructions]`. */
  args: string
  description: string
  label: string
  noun: string
  cancellable: boolean
  /** Who carries it out: the session's agent, or this web app, which then never sends it. */
  runs: 'agent' | 'web'
}

/** The context a live session uses, as its agent last reported it: tokens used of `size`. */
export interface ContextUsage {
  used: number
  size: number
}

/**
 * An opened session: its conversation (empty and `unavailable` when it cannot be read), and for
 * a live one what waits and what can be switched. `seq` is the last event the view includes.
 * An ended session has no `pending` or `queued`, and `null` models, modes and efforts.
 * `canSendNow`: the agent can be made to read the queued prompts at once (PRD-49); `sendingNow`:
 * it is being asked to. Missing is the same as `false`.
 */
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
  /**
   * The efforts of the model in use, and the one it works with; an older core has neither. No
   * efforts: the model has none. No `effort`: not known.
   */
  efforts?: Choice[] | null
  effort?: string | null
  /**
   * The context usage the agent of a live session reported last; `null` (or missing, from an
   * older core) when it has not reported any yet and for an ended session.
   */
  usage?: ContextUsage | null
  sendingNow?: boolean
  canSendNow?: boolean
}

/** Hub's list, with the `seq` of the last event it includes and the id of the core's run. */
export interface SessionList {
  sessions: Session[]
  seq: number
  run: string
  /**
   * Another machine's list only: the core cannot reach it (`offline`) or its Hub's API differs
   * (`incompatible`), and the list is the one the core kept from when it last could (`seq` 0).
   */
  offline?: boolean
  incompatible?: boolean
}

/** One window of an agent's quota: how much is used, in basis points, and when it resets. */
export interface QuotaWindow {
  id: string
  label: string
  /** Used, in basis points (1 bp = 0.01 %); may be over 10000. */
  usedBp: number
  /** Unix seconds, or `null` when the agent gave none. */
  resetsAt: number | null
}

/** Windows shown together: a `label` of `null` puts them on the agent's own line. */
export interface QuotaGroup {
  id: string
  label: string | null
  title: string | null
  windows: QuotaWindow[]
}

export interface Quota {
  groups: QuotaGroup[]
}

/** Why the last read of an agent's quota failed. */
export type QuotaError =
  | { kind: 'not_signed_in'; hint: string | null }
  | { kind: 'stale' }
  | { kind: 'unavailable'; message: string }

/**
 * An agent's quota as the core last read it: both `null` while not read yet; both set when
 * the last read failed after an earlier one worked.
 */
export interface AgentQuota {
  agentId: string
  quota: Quota | null
  /** Unix seconds of the last read that worked. */
  updatedAt: number | null
  error: QuotaError | null
  /** Its work is held back so that it does not spend extra usage (PRD-58): until when (unix
   *  seconds), and whether it had begun to. */
  paused?: { until: number; spending: boolean }
}

export interface QuotaList {
  seq: number
  quotas: AgentQuota[]
}

/** The quota of every agent with a conversation on Hub's list, with the `seq` it includes. */
export async function getQuotas(m: MachineId = 'local'): Promise<QuotaList> {
  const res = await request('GET', '/api/quotas', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as QuotaList
}

/** Lets the agent spend extra usage until the reset its work is held back for. */
export async function allowExtraUsage(agentId: string, m: MachineId = 'local'): Promise<void> {
  const path = `/api/quotas/${encodeURIComponent(agentId)}/allow-extra`
  await request('POST', path, {}, TIMEOUT_MS, { machine: m })
}

/** A session found in an agent's own history for a folder. */
export interface ExistingSession {
  agentSessionId: string
  title: string
  updatedAt: number | null
  /** Already on Hub's list. */
  added: boolean
}

/** Hub's sessions, with the `seq` of the last event the list includes. */
export async function listSessions(m: MachineId = 'local'): Promise<SessionList> {
  const res = await request('GET', '/api/sessions', undefined, TIMEOUT_MS, { machine: m })
  return (await res.json()) as SessionList
}

/** The `owner` of every running session on the other machines that is this Hub's. */
export async function getLaunches(): Promise<string[]> {
  // Quiet: without it only those sessions cannot be acted on.
  const res = await request('GET', '/api/launches', undefined, TIMEOUT_MS, { quiet: true })
  return ((await res.json()) as { owners: string[] }).owners
}

/**
 * Reads a session's conversation: a live session's from the core, an ended one's from the
 * agent's history. `quiet` (for reads in the background): failing to reach the core, a timeout or
 * a 5xx only throws `Unreachable`, without showing "Can't reach".
 */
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

/**
 * Takes a session off Hub's list (ending it first when it runs); the agent's history is not
 * touched.
 */
export async function deleteSession(id: string, m: MachineId = 'local'): Promise<void> {
  const path = `/api/sessions/${encodeURIComponent(id)}`
  await request('DELETE', path, undefined, LONG_TIMEOUT_MS, { machine: m })
}

const sessionPath = (id: string, rest: string) => `/api/sessions/${encodeURIComponent(id)}/${rest}`

/**
 * Starts the agent's CLI in `cwd` and sends it `text`. Not sent twice: a second call would start
 * a second session.
 */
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

/**
 * Sends a prompt (while a turn runs the agent reads it after its step); answers its queue id. With
 * `pictures`, the ids of uploaded ones (PRD-51), `text` may be empty; one the core no longer has is
 * a 409 `PICTURE_GONE`.
 */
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

/**
 * The Hub's own commands (PRD-21, ADR-21-1: the list is defined once, in the core). `quiet` (for
 * the read on signing in): failing to reach the core, a timeout or a 5xx only throws
 * `Unreachable`, without showing "Can't reach".
 */
export async function getCommands(
  { quiet = false }: { quiet?: boolean } = {},
  m: MachineId = 'local',
): Promise<CommandSpec[]> {
  const res = await request('GET', '/api/commands', undefined, TIMEOUT_MS, { quiet, machine: m })
  return ((await res.json()) as { commands: CommandSpec[] }).commands
}

/**
 * Sends one of the Hub's commands (queued while a turn runs, until it ends); answers its queue id.
 * Without `args` the body has no `args` key. A command of the same name already queued or
 * running is refused (409 `COMMAND_PENDING`).
 */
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

/**
 * Takes a queued command off the queue (204). Not queued any more → 404 `NOT_QUEUED`; a prompt,
 * or a command that cannot be cancelled → 409 `NOT_CANCELLABLE`.
 */
export async function cancelQueued(id: string, queueId: string, m: MachineId = 'local'): Promise<void> {
  const path = sessionPath(id, `queue/${encodeURIComponent(queueId)}`)
  await request('DELETE', path, undefined, TIMEOUT_MS, { machine: m })
}

/**
 * Makes the agent read every message it has not read yet at once (PRD-49); answered once it did, or
 * could not (424 `AGENT_ERROR`), which takes the core up to 10 seconds.
 */
export async function sendNow(id: string, m: MachineId = 'local'): Promise<void> {
  await request('POST', sessionPath(id, 'send-now'), {}, SLOW_TIMEOUT_MS, { machine: m })
}

/** Asks the agent to stop the turn; answered once it did. */
export async function interruptSession(id: string, m: MachineId = 'local'): Promise<void> {
  await request('POST', sessionPath(id, 'interrupt'), {}, TIMEOUT_MS, { machine: m })
}

/** Asks the agent to stop one piece of background work; answered once it took it (PRD-20). */
export async function stopBackgroundTask(
  sessionId: string,
  taskId: string,
  m: MachineId = 'local',
): Promise<void> {
  const path = sessionPath(sessionId, `background/${encodeURIComponent(taskId)}/stop`)
  await request('POST', path, {}, TIMEOUT_MS, { machine: m })
}

/**
 * Pins or unpins a session; answers the session as the core now has it. The list changes when
 * the core's `session.patch` arrives, not here.
 */
export async function setPinned(id: string, pinned: boolean, m: MachineId = 'local'): Promise<Session> {
  const res = await request('PUT', sessionPath(id, 'pin'), { pinned }, TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

/**
 * Renames a session; answers the session as the core now has it. The list changes when the
 * core's `session.updated` arrives, not here.
 */
export async function renameSession(id: string, title: string, m: MachineId = 'local'): Promise<Session> {
  const res = await request('PUT', sessionPath(id, 'title'), { title }, TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

/** Tells the core the session's result was seen. Never fails. */
export async function markSeen(id: string, m: MachineId = 'local'): Promise<void> {
  try {
    // Kept alive: a result seen just before the page is left (or reloaded) still counts as seen.
    await request('POST', sessionPath(id, 'seen'), {}, TIMEOUT_MS, { keepalive: true, machine: m })
  } catch {
    // Not sent again: the next time the result is seen sends it anew, and a 404 means the
    // session was just removed. Failures that concern the whole app were shown by request().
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

/** Switches the model; answered with the model once the agent switched. */
export async function setModel(id: string, model: string, m: MachineId = 'local'): Promise<string> {
  const res = await request('PUT', sessionPath(id, 'model'), { model }, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { model: string }).model
}

/** Switches the mode; answered with the mode once the agent switched. */
export async function setMode(id: string, mode: string, m: MachineId = 'local'): Promise<string> {
  const res = await request('PUT', sessionPath(id, 'mode'), { mode }, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { mode: string }).mode
}

/** Switches the effort; answered with the effort once the agent switched. */
export async function setEffort(id: string, effort: string, m: MachineId = 'local'): Promise<string> {
  const res = await request('PUT', sessionPath(id, 'effort'), { effort }, TIMEOUT_MS, { machine: m })
  return ((await res.json()) as { effort: string }).effort
}

/** Asks the agent's CLI to end; answered without waiting for it. */
export async function endSession(id: string, m: MachineId = 'local'): Promise<void> {
  await request('POST', sessionPath(id, 'end'), {}, TIMEOUT_MS, { machine: m })
}

/**
 * Starts the agent's CLI on the session again. `replaces`: an empty session the core removes once
 * this one runs.
 */
export async function resumeSession(
  id: string,
  m: MachineId = 'local',
  replaces?: string,
): Promise<Session> {
  const body = replaces === undefined ? {} : { replaces }
  const res = await request('POST', sessionPath(id, 'resume'), body, SLOW_TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

/** Makes a running session this Hub's; what it does goes on. One that ended is a 409. */
export async function takeOver(id: string, m: MachineId = 'local'): Promise<Session> {
  // One still starting answers only once it runs.
  const res = await request('POST', sessionPath(id, 'take-over'), {}, SLOW_TIMEOUT_MS, { machine: m })
  return (await res.json()) as Session
}

/**
 * The sessions an agent has in its own history for the folder `cwd`. `session`: a conversation of
 * that agent whose running CLI the core can ask, which is faster than starting one.
 */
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

/** A folder an agent used; `used` grows with every use on its machine, across its agents. */
export interface RecentFolder {
  path: string
  used: number
}

/**
 * The folders the agent last started or added a session in, the latest first. `quiet`: the
 * caller takes any failure as an empty list, so it must not show "Can't reach".
 */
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
  // A core older than PRD-37 sends no `used`.
  return folders.map((f) => ({ path: f.path, used: typeof f.used === 'number' ? f.used : 0 }))
}

/** Puts one of an agent's existing sessions on Hub's list. `session`: as for `listExisting`. */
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

/**
 * Whether a picture's copy is still there (PRD-24 I3): `present`, or `expired` when the core
 * answers 404 (gone, or older than 30 days). Any other answer throws its ApiError; a core that
 * cannot be reached throws `Unreachable` without the app's "Can't reach" (`quiet`).
 */
export async function getPicture(id: string, m: MachineId = 'local'): Promise<'present' | 'expired'> {
  return isKept(`/api/pictures/${encodeURIComponent(id)}`, m)
}

/** The path of a picture the user sent (PRD-51), for `machinePath`. */
export const sentPicturePath = (id: string) => `/api/attachments/${encodeURIComponent(id)}`

/** As `getPicture`, for a picture the user sent. */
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

/** How the core's connection to a machine is. */
export type MachineState = 'connected' | 'connecting' | 'offline'

/** Something about a machine its user may want to fix (`user`: whose account it concerns). */
export interface MachineWarning {
  kind: 'linger' | 'session_bound' | 'unofficial' | 'unchecked'
  user?: string
}

/**
 * A machine the Hub manages, as `GET /api/machines` lists it. `reason` says why it is not
 * connected (`null` when it is); `actions` what the user can do about it. `compatible` is false
 * when its Hub's API differs from this one's; the version and API are `null` until known.
 */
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
  /** What its Hub can do beyond its API version (`files`: PRD-37; `files-manage`: PRD-38);
   *  missing from a core older than that list. */
  features?: string[]
  /** The program found there while `reason` is `unofficial`, for `trustBuild` (PRD-59). */
  heldBuild?: string
}

export interface HubInfo {
  api: number
  version: string
  pid: number
  /** Missing from a core older than PRD-37. */
  os?: 'linux' | 'windows'
  features?: string[]
}

/** `quiet`: failing to reach the core only throws `Unreachable` (while waiting for it to restart). */
export async function getHubInfo({ quiet = false }: { quiet?: boolean } = {}): Promise<HubInfo> {
  const res = await request('GET', '/api/hub', undefined, TIMEOUT_MS, { quiet })
  return (await res.json()) as HubInfo
}

/**
 * How the last update of a machine's Hub went (PRD-35). `failed`'s `message` is what the update
 * printed: it already names the step and the log, and may span lines.
 */
export type UpdateResult =
  | { status: 'running' }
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

/** The machines one update set out to update (this one when `local`); the core keeps it. */
export interface UpdateBatch {
  id: string
  local: boolean
  machines: MachineId[]
  /** The remote machines were started (or given up on): one without an update has none to come. */
  started: boolean
}

/**
 * What `GET /api/machines` says of a machine's update, beside its view: the core compares the
 * versions (`hasUpdate`: the latest release is newer; `newerThanLocal`: it is newer than this
 * one); both are false while it is not connected.
 */
export interface MachineUpdateInfo {
  update: UpdateResult | null
  hasUpdate: boolean
  newerThanLocal: boolean
}

/** This machine's Hub as `GET /api/machines` describes it. */
export interface LocalHub {
  version: string
  api: number
  update: UpdateResult | null
  hasUpdate: boolean
}

export interface MachineList {
  /** In the order they were added; this one is not on it. */
  machines: (MachineView & MachineUpdateInfo)[]
  configHosts: string[]
  /** The latest release this machine found; `null` when it never found one or does not look. */
  latest: string | null
  local: LocalHub
  batch: UpdateBatch | null
}

export async function listMachines(): Promise<MachineList> {
  const res = await request('GET', '/api/machines')
  return (await res.json()) as MachineList
}

/**
 * Starts updating this machine's Hub (`local`) and the `machines` given; answers what the core
 * set out to do: it adds this machine when it is behind and others are asked for. Their progress
 * comes as `machine.update` events.
 */
export async function startUpdate(body: {
  local: boolean
  machines: MachineId[]
}): Promise<{ local: boolean; machines: MachineId[] }> {
  const res = await request('POST', '/api/update', body)
  return (await res.json()) as { local: boolean; machines: MachineId[] }
}

/**
 * Has this machine look for the latest release now; back once it has, found or not. What it knows
 * then is in `GET /api/machines`.
 */
export async function checkForUpdate(): Promise<void> {
  await request('POST', '/api/update/check', undefined, SLOW_TIMEOUT_MS, { quiet: true })
}

// Managing the other machines. These are the local core's own endpoints (`/api/machines/<id>/…`
// without a further `/api`), so none of them takes a machine.

const machineAt = (id: string, rest = '') => `/api/machines/${encodeURIComponent(id)}${rest}`

export async function renameMachine(id: string, name: string): Promise<MachineView> {
  const res = await request('PATCH', machineAt(id), { name })
  return (await res.json()) as MachineView
}

/** Forgets the machine; its Hub keeps running there. */
export async function removeMachine(id: string): Promise<void> {
  await request('DELETE', machineAt(id))
}

/**
 * Connects to the machine again; with `password`, first puts this Hub's key on it. How it went
 * comes as `machine.state` events.
 */
export async function connectMachine(id: string, password?: string): Promise<void> {
  await request('POST', machineAt(id, '/connect'), password === undefined ? {} : { password })
}

/** A host key the core read from a machine, to be accepted by `probe` while it lasts. */
export interface HostKeyProbe {
  probe: string
  fingerprint: string
  keyType: string
}

/** Reads the machine's host key as it is now (the core waits up to 20 seconds for it). */
export async function probeHostKey(id: string): Promise<HostKeyProbe> {
  const res = await request('POST', machineAt(id, '/host-key/probe'), {}, SLOW_TIMEOUT_MS)
  return (await res.json()) as HostKeyProbe
}

/** Trusts the host key `probe` read from now on. */
export async function acceptHostKey(id: string, probe: string): Promise<void> {
  await request('POST', machineAt(id, '/host-key'), { probe })
}

/** Connects to the machine though its program `build` is no official release, from now on. */
export async function trustBuild(id: string, build: string): Promise<void> {
  await request('POST', machineAt(id, '/trust-build'), { build })
}

/** What the core found at an SSH target, for adding it as a machine. */
export interface TargetProbe {
  /** Names this check while it lasts, for `addMachine`. */
  probe: string
  /** Where the target leads, after `~/.ssh/config`. */
  resolved: { host: string; port: number; user: string }
  keyType: string
  fingerprint: string
  /** Whether a key of this computer already signs in there (otherwise a password will be asked). */
  keyWorks: boolean
  suggestedName: string
}

/**
 * Reads the host key at `target` (a Host of `~/.ssh/config`, or `user@host[:port]`); the core
 * runs `ssh -G`, then waits up to 20 seconds for the key.
 */
export async function probeTarget(target: string): Promise<TargetProbe> {
  const res = await request('POST', '/api/machines/probe', { target }, SLOW_TIMEOUT_MS)
  return (await res.json()) as TargetProbe
}

/**
 * Adds the machine `probe` checked, trusting the host key it read; its progress comes as
 * `machine.add` events of `job`. `password` is used once, to put this Hub's key on it.
 */
export async function addMachine(
  probe: string,
  name: string,
  password?: string,
): Promise<{ job: string }> {
  const body = password === undefined ? { probe, name } : { probe, name, password }
  const res = await request('POST', '/api/machines', body)
  return (await res.json()) as { job: string }
}

/**
 * Stops a job adding a machine; it then ends `failed` `CANCELLED`, undoing what it did. A job
 * already over answers 404.
 */
export async function cancelAddJob(job: string): Promise<void> {
  await request('DELETE', `/api/machines/jobs/${encodeURIComponent(job)}`)
}

/** Installs the Hub on the machine again; its progress comes as `machine.add` events of `job`. */
export async function redeployMachine(id: string): Promise<{ job: string }> {
  const res = await request('POST', machineAt(id, '/redeploy'), {})
  return (await res.json()) as { job: string }
}

// Passkeys (PRD-27): setting one up for this device and unlocking with it. The binary fields are
// base64url without padding; webauthn.ts turns them into bytes for the browser and back.

/** `POST /api/passkey/register/options`' `publicKey`: what `navigator.credentials.create` takes. */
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

/** `POST /api/unlock/passkey/options`' `publicKey`: what `navigator.credentials.get` takes. */
export interface UnlockOptions {
  challenge: string
  rpId: string
  allowCredentials: { type: 'public-key'; id: string }[]
  userVerification?: UserVerificationRequirement
  timeout?: number
}

/** A new passkey, as `POST /api/passkey/register` takes it. */
export interface RegisterCredential {
  id: string
  rawId: string
  type: 'public-key'
  response: { clientDataJSON: string; attestationObject: string }
}

/** A passkey's answer to a challenge, as `POST /api/unlock/passkey` takes it. */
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

/**
 * Asks to set up a passkey for this device. Without `password` only right after signing in
 * (`400 PASSWORD_REQUIRED` later); a password given is always checked (`401 WRONG_PASSWORD`, the
 * fifth `UNLOCK_SIGNED_OUT`).
 */
export async function registerOptions(password?: string): Promise<RegisterOptions> {
  const body = password === undefined ? {} : { password }
  const res = await request('POST', '/api/passkey/register/options', body)
  return ((await res.json()) as { publicKey: RegisterOptions }).publicKey
}

/** Saves the passkey `navigator.credentials.create` made (`webauthn.createCredential`). */
export async function registerPasskey(body: { credential: RegisterCredential }): Promise<void> {
  await request('POST', '/api/passkey/register', body)
}

/** A challenge to unlock with this device's passkey. Quiet: the lock screen shows an unreachable core itself. */
export async function unlockOptions(): Promise<UnlockOptions> {
  const res = await request('POST', '/api/unlock/passkey/options', undefined, TIMEOUT_MS, {
    quiet: true,
  })
  return ((await res.json()) as { publicKey: UnlockOptions }).publicKey
}

/** Unlocks this device with the passkey's answer (`webauthn.getAssertion`). Quiet, as `unlock`. */
export async function unlockWithPasskey(body: { credential: AssertionCredential }): Promise<void> {
  await request('POST', '/api/unlock/passkey', body, TIMEOUT_MS, { quiet: true })
}

/** A signed-in browser, as the device list shows it (PRD-27). */
export interface Device {
  id: string
  name: string
  thisDevice: boolean
  state: 'in_use' | 'locked'
  /** Unix seconds; `null` when it was never used since signing in. */
  lastUsedAt: number | null
  passkey: boolean
  /** Whether that sign-in has push notifications on (PRD-25); older cores leave it out (off). */
  notifications?: boolean
}

/**
 * The signed-in devices, this one first. Quiet: the list shows its own error instead of the
 * app's "Can't reach".
 */
export async function listDevices(): Promise<Device[]> {
  const res = await request('GET', '/api/devices', undefined, TIMEOUT_MS, { quiet: true })
  return ((await res.json()) as { devices: Device[] }).devices
}

/**
 * Renames a device; answers it as the core now has it. Quiet: the list says the rename failed
 * itself, also when the core cannot be reached.
 */
export async function renameDevice(id: string, name: string): Promise<Device> {
  const path = `/api/devices/${encodeURIComponent(id)}`
  const res = await request('PATCH', path, { name }, TIMEOUT_MS, { quiet: true })
  return (await res.json()) as Device
}

/** Signs a device out (this one too: then like signing out). Quiet, as `renameDevice`. */
export async function removeDevice(id: string): Promise<void> {
  const path = `/api/devices/${encodeURIComponent(id)}`
  await request('DELETE', path, undefined, TIMEOUT_MS, { quiet: true })
}

/**
 * The core's VAPID public key (base64url), for subscribing this browser to pushes (PRD-25).
 * Quiet: turning notifications on says itself that the Hub can't be reached.
 */
export async function getPushKey(): Promise<string> {
  const res = await request('GET', '/api/push/key', undefined, TIMEOUT_MS, { quiet: true })
  return ((await res.json()) as { publicKey: string }).publicKey
}

/**
 * Gives the core this browser's push subscription, for this sign-in. With `test` the core sends
 * a test notice first and answers once it went out (up to about 10 seconds), hence the longer
 * wait. Quiet, as `getPushKey`.
 */
export async function putPushSubscription(sub: PushSubscriptionJSON, test: boolean): Promise<void> {
  await request('PUT', '/api/push/subscription', { ...sub, test }, SLOW_TIMEOUT_MS, { quiet: true })
}

/** Tells the core to send this sign-in no more pushes. Quiet, as `getPushKey`. */
export async function deletePushSubscription(): Promise<void> {
  await request('DELETE', '/api/push/subscription', undefined, TIMEOUT_MS, { quiet: true })
}
