// The outside services the Hub gives its agents tools of (PRD-72), as Settings shows them. Each
// Hub has its own, so only this machine's core is asked. Every request is `quiet`: a service that
// is slow, or a core that is, must not put "Can't reach" in place of the whole page.
//
// Signing in leaves the page: the service's sign-in page opens in this tab and sends the browser back
// to `/services/callback`. That request carries no cookie (`SameSite=Strict`), so what the address
// says goes to the core in a request of the page's own, once it is unlocked. Until then it is only in
// memory: whoever has the code could sign in with it.
//
// Kept outside the dialog, as locking and closing it unmount it.
import { reactive } from 'vue'
import { ApiError, reasonOf, request, SLOW_TIMEOUT_MS, TIMEOUT_MS } from './api'
import { onAgentEvent, onResync } from './events'
import { texts } from './texts'

export type ToolSetting = 'off' | 'ask' | 'allow'

export interface ServiceTool {
  /** Its name at the service. */
  name: string
  title: string | null
  description: string
  readOnly: boolean
  setting: ToolSetting
  /** Why no agent can use it. */
  unusable: 'badName' | 'sameName' | null
}

export interface Service {
  id: string
  name: string
  about: string
  state: 'off' | 'connected' | 'signInAgain'
  /** Why it is `signInAgain`. */
  problem: string | null
  account: string | null
  sites: string[]
  /** Unix seconds when the tools were last read. */
  listedAt: number | null
  /** Why the tools could not be read since. */
  listProblem: string | null
  tools: ServiceTool[]
}

/** A setting the core has not answered for yet. */
interface Change {
  setting: ToolSetting
  /** The last request to set it. */
  put: number
}

interface Problem {
  text: string
  /** The state that shows it was overcome after all. */
  until: Service['state'] | null
}

const fresh = () => ({
  /** As last read; `null` until then. */
  list: null as Service[] | null,
  /** Why the last reading failed. */
  loadProblem: null as string | null,
  /** By service and tool (`changeKey`): shown instead of what was read. */
  changes: new Map<string, Change>(),
  /** Why the last thing done with a service did not work, by its id. */
  problems: new Map<string, Problem>(),
  /** The ids of the services being connected or disconnected. */
  busy: new Set<string>(),
  /** The sign-in being completed; `service` is `UNKNOWN` when this tab does not know whose it is. */
  signingIn: null as { service: string } | null,
})

/** In place of a service's id. */
export const UNKNOWN = ''

export const servicesState = reactive(fresh())

/** For what changes something: why it failed is said at the service. */
const REASONED = { quiet: true, apiErrors: true }

let ticks = 0
/** When the reading shown was asked for: an older one that answers late is dropped. */
let shown = 0
/** When each service was last answered for by itself: a reading asked for earlier is older. */
const answered = new Map<string, number>()
/** The last change of each service's settings: they go one by one, so the core ends with the last. */
const queues = new Map<string, Promise<void>>()
/** Changes on signing out: what was asked before is nobody's. */
let epoch = 0

/** What to say of a call that failed. */
function whyOf(e: unknown): string {
  return e instanceof ApiError ? reasonOf(e) : texts.hubUnreachable
}

const serviceOf = (id: string) => servicesState.list?.find((s) => s.id === id)

function dropOvercome() {
  const { list, problems } = servicesState
  for (const { id, state } of list ?? []) {
    if (problems.get(id)?.until === state) problems.delete(id)
  }
}

function failed(service: string, e: unknown, until: Problem['until']) {
  servicesState.problems.set(service, { text: whyOf(e), until })
  dropOvercome()
}

export async function loadServices(): Promise<void> {
  const asked = ++ticks
  const mine = epoch
  let list: Service[] | null = null
  let problem: string | null = null
  try {
    const res = await request('GET', '/api/services', undefined, TIMEOUT_MS, { quiet: true })
    list = ((await res.json()) as { services: Service[] }).services
  } catch (e) {
    problem = whyOf(e)
  }
  if (mine !== epoch || asked < shown) return
  shown = asked
  servicesState.loadProblem = problem
  if (!list) return
  servicesState.list = list.map((s) =>
    asked < (answered.get(s.id) ?? 0) ? (serviceOf(s.id) ?? s) : s,
  )
  dropOvercome()
}

/** Has the core ask the services for their tools; what is new comes with `services.changed`. */
export async function refreshServices(): Promise<void> {
  try {
    await request('POST', '/api/services/refresh', {}, TIMEOUT_MS, { quiet: true })
  } catch {
    // The page shows the tools read last.
  }
}

const changeKey = (service: string, tool: string) => `${service}/${tool}`

/** What the agents may do with `tool`, as the user set it last. */
export function settingOf(service: string, tool: ServiceTool): ToolSetting {
  return servicesState.changes.get(changeKey(service, tool.name))?.setting ?? tool.setting
}

/** Sets `tools` of `service`, all or none: shown at once, and taken back when it does not work. */
export function setTools(service: string, tools: string[], setting: ToolSetting): Promise<void> {
  const { changes, problems } = servicesState
  const put = ++ticks
  const mine = epoch
  for (const tool of tools) changes.set(changeKey(service, tool), { setting, put })
  problems.delete(service)
  const send = async () => {
    if (mine !== epoch) return
    const asked = ++ticks
    try {
      const path = `/api/services/${encodeURIComponent(service)}/tools`
      const set = Object.fromEntries(tools.map((tool) => [tool, setting]))
      const res = await request('PUT', path, { set }, TIMEOUT_MS, REASONED)
      const now = (await res.json()) as Service
      if (mine === epoch) takeSet(now, tools, asked)
    } catch (e) {
      // Set again meanwhile, what became of this one no longer matters.
      const isLast = tools.some((tool) => changes.get(changeKey(service, tool))?.put === put)
      if (mine === epoch && isLast) failed(service, e, null)
    }
    for (const tool of tools) {
      const key = changeKey(service, tool)
      if (changes.get(key)?.put === put) changes.delete(key)
    }
  }
  const done = (queues.get(service) ?? Promise.resolve()).then(send)
  queues.set(service, done)
  return done
}

/** Takes the answer to setting `tools`, asked for at `asked`. */
function takeSet(now: Service, tools: string[], asked: number) {
  const list = servicesState.list
  const at = list?.findIndex((s) => s.id === now.id) ?? -1
  if (!list || at < 0) return
  answered.set(now.id, ++ticks)
  if (asked > shown) {
    list[at] = now
    dropOvercome()
    return
  }
  // Read again meanwhile, which can say more than this answer: only the settings are news.
  for (const tool of list[at]!.tools) {
    if (!tools.includes(tool.name)) continue
    tool.setting = now.tools.find((t) => t.name === tool.name)?.setting ?? tool.setting
  }
}

/** The page's own address, and leaving it; a test replaces them (jsdom cannot). */
export const browser = {
  origin: (): string => location.origin,
  open: (url: string): void => location.assign(url),
}

const SIGNING_IN_KEY = 'alweice-hub.signing-in-to'

/** Calls `stays` when the page is still used after `browser.open`. */
function whenNotLeft(stays: () => void) {
  const stop = () => {
    clearTimeout(limit)
    window.navigation?.removeEventListener('navigateerror', again)
    window.removeEventListener('beforeunload', asked)
    window.removeEventListener('pageshow', shownAgain)
  }
  const again = () => {
    stop()
    stays()
  }
  // Asked whether to leave words that are not saved (App.vue), the user can say no. The browser
  // tells nobody; the page only goes on.
  const asked = (e: BeforeUnloadEvent) => {
    if (e.defaultPrevented) setTimeout(again)
  }
  // Back from the sign-in page, a browser can show this page as it was left.
  const shownAgain = (e: PageTransitionEvent) => {
    if (e.persisted) again()
  }
  // A page that never comes (an answer without one) is told by nothing.
  const limit = setTimeout(again, SLOW_TIMEOUT_MS)
  // The user stopped the browser from loading it.
  window.navigation?.addEventListener('navigateerror', again)
  window.addEventListener('beforeunload', asked)
  window.addEventListener('pageshow', shownAgain)
}

/** Opens the sign-in page of `service` in this tab. */
export async function connectService(service: string): Promise<void> {
  const { busy, problems } = servicesState
  if (busy.has(service)) return
  const mine = epoch
  busy.add(service)
  problems.delete(service)
  problems.delete(UNKNOWN)
  let url: string
  try {
    const path = `/api/services/${encodeURIComponent(service)}/connect`
    const res = await request('POST', path, {}, SLOW_TIMEOUT_MS, REASONED)
    url = ((await res.json()) as { url: string }).url
  } catch (e) {
    if (mine !== epoch) return
    busy.delete(service)
    failed(service, e, 'connected')
    return
  }
  if (mine !== epoch) return
  try {
    sessionStorage.setItem(SIGNING_IN_KEY, service)
  } catch {
    // Coming back, the page does not say at which service.
  }
  whenNotLeft(() => busy.delete(service))
  browser.open(url)
}

/** Signs out of `service`. That it is off comes with `services.changed`. */
export async function disconnectService(service: string): Promise<void> {
  const { busy, problems } = servicesState
  if (busy.has(service)) return
  const mine = epoch
  busy.add(service)
  problems.delete(service)
  try {
    const path = `/api/services/${encodeURIComponent(service)}/sign-in`
    await request('DELETE', path, undefined, SLOW_TIMEOUT_MS, REASONED)
  } catch (e) {
    if (mine === epoch) failed(service, e, 'off')
  }
  if (mine === epoch) busy.delete(service)
}

/** What the service sent the browser back with, as the core takes it. */
type Answer = { state: string } & ({ code: string } | { error: string; errorDescription?: string })
/** Set once the browser came back; `answer` is `null` when the address said nothing. */
let cameBack: { answer: Answer | null } | null = null

/** Takes the query of `/services/callback`, before the address is changed. */
export function keepAnswer(query: Record<string, unknown>): void {
  const { state, code, error, error_description: errorDescription } = query
  let answer: Answer | null = null
  if (typeof state === 'string') {
    if (typeof error === 'string') {
      answer = { state, error }
      if (typeof errorDescription === 'string') answer.errorDescription = errorDescription
    } else if (typeof code === 'string') {
      answer = { state, code }
    }
  }
  cameBack = { answer }
}

/** The service this tab went to sign in to. */
function takeSigningIn(): string {
  try {
    const service = sessionStorage.getItem(SIGNING_IN_KEY)
    sessionStorage.removeItem(SIGNING_IN_KEY)
    return service ?? UNKNOWN
  } catch {
    return UNKNOWN
  }
}

/**
 * Hands the core what the browser came back with, once; whether it came back at all. Only for a page
 * that is signed in and not locked.
 */
export function finishSignIn(): boolean {
  if (!cameBack) return false
  const { answer } = cameBack
  cameBack = null
  if (answer) void sendAnswer(answer, takeSigningIn())
  return true
}

async function sendAnswer(answer: Answer, service: string) {
  const mine = epoch
  servicesState.signingIn = { service }
  try {
    await request('POST', '/api/services/callback', answer, SLOW_TIMEOUT_MS, REASONED)
    if (mine === epoch) await loadServices()
  } catch (e) {
    if (mine !== epoch) return
    // Cancelled by the user, who knows.
    if (!(e instanceof ApiError && e.code === 'SIGN_IN_CANCELLED')) failed(service, e, 'connected')
  }
  if (mine === epoch) servicesState.signingIn = null
}

/** Reads the services now and whenever they change; returns how to stop. */
export function followServices(): () => void {
  const stops = [
    onAgentEvent((e) => {
      if (e.type === 'services.changed' && e.machine === 'local') void loadServices()
    }),
    onResync(() => void loadServices()),
  ]
  void loadServices()
  return () => stops.forEach((stop) => stop())
}

/** Forgets everything, as on signing out. */
export function resetServices(): void {
  epoch++
  cameBack = null
  answered.clear()
  queues.clear()
  Object.assign(servicesState, fresh())
}
