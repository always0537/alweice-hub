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
import { ApiError, type MachineId, reasonOf, request, SLOW_TIMEOUT_MS, TIMEOUT_MS } from './api'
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

/** What is set for the agents of one machine; what is not there is on. */
export interface ServiceSwitches {
  /** The ids of the agents it is off for. */
  off: string[]
  /** By the project's key and the kind of agent: counts before what is set for the agent. */
  projects: Record<string, Record<string, boolean>>
}

/** Whose switch: an agent's, or that of the agents of one kind in a project (its key). */
export type SwitchPlace = { machine: MachineId } & (
  | { agent: string }
  | { project: string; kind: string }
)

export interface Service {
  id: string
  name: string
  about: string
  signInHint: string | null
  app: { hint: string; clientId: string | null } | null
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
  /** By the machine's id; one without any is not there. */
  switches: Partial<Record<MachineId, ServiceSwitches>>
}

/** A setting the core has not answered for yet. */
interface Change {
  /** Of a tool, or of a switch, where `null` is that nothing is set for the project. */
  value: ToolSetting | boolean | null
  /** The last request to set it. */
  put: number
}

interface Problem {
  text: string
  /** The state that shows it was overcome after all. */
  until: Service['state'] | null
  /** Only told where this is the page's `placeOf`; `null`: everywhere. */
  at: string | null
}

const fresh = () => ({
  /** As last read; `null` until then. */
  list: null as Service[] | null,
  /** Why the last reading failed. */
  loadProblem: null as string | null,
  /** By service, and tool or switch (`toolKey`, `switchKey`): shown instead of what was read. */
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
export function whyOf(e: unknown): string {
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
  servicesState.problems.set(service, { text: whyOf(e), until, at: null })
  dropOvercome()
}

const placeOf = (machine: MachineId, project: string | null) => JSON.stringify([machine, project])

/** What to say at `service` while the page is about `project`, or all of them, on `machine`. */
export function problemOf(
  service: string,
  machine: MachineId,
  project: string | null,
): string | null {
  const problem = servicesState.problems.get(service)
  if (!problem) return null
  return problem.at === null || problem.at === placeOf(machine, project) ? problem.text : null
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

const toolKey = (service: string, tool: string) => JSON.stringify([service, tool])

/** What the agents may do with `tool`, as the user set it last. */
export function settingOf(service: string, tool: ServiceTool): ToolSetting {
  const change = servicesState.changes.get(toolKey(service, tool.name))
  return change ? (change.value as ToolSetting) : tool.setting
}

/** Sets `tools` of `service`, all or none: shown at once, and taken back when it does not work. */
export function setTools(service: string, tools: string[], setting: ToolSetting): Promise<void> {
  return change(service, {
    keys: tools.map((tool) => toolKey(service, tool)),
    value: setting,
    path: 'tools',
    body: { set: Object.fromEntries(tools.map((tool) => [tool, setting])) },
    copy(from, to) {
      for (const tool of to.tools) {
        if (!tools.includes(tool.name)) continue
        tool.setting = from.tools.find((t) => t.name === tool.name)?.setting ?? tool.setting
      }
    },
    failed: (e) => failed(service, e, null),
  })
}

const switchKey = (service: string, place: SwitchPlace) =>
  JSON.stringify(
    'agent' in place
      ? [service, place.machine, place.agent]
      : [service, place.machine, place.project, place.kind],
  )

/** As read; `null` when nothing is set for the project. */
function readSwitch({ switches }: Service, place: SwitchPlace): boolean | null {
  const here = switches[place.machine]
  if ('agent' in place) return !here?.off.includes(place.agent)
  return here?.projects[place.project]?.[place.kind] ?? null
}

function writeSwitch({ switches }: Service, place: SwitchPlace, on: boolean | null) {
  const here = (switches[place.machine] ??= { off: [], projects: {} })
  if ('agent' in place) {
    here.off = here.off.filter((id) => id !== place.agent)
    if (on === false) here.off.push(place.agent)
    return
  }
  const kinds = (here.projects[place.project] ??= {})
  if (on === null) delete kinds[place.kind]
  else kinds[place.kind] = on
}

/** Whether `service` is on there, as the user set it last; `null`: nothing is set for the project. */
export function switchOf(service: Service, place: SwitchPlace): boolean | null {
  const change = servicesState.changes.get(switchKey(service.id, place))
  return change ? (change.value as boolean | null) : readSwitch(service, place)
}

/** Whether the core has not answered yet for what was set there last. */
export const isSwitching = (service: string, place: SwitchPlace) =>
  servicesState.changes.has(switchKey(service, place))

/** Turns `service` on or off there, as `setTools` does; `null` takes back what a project has. */
export function setSwitch(service: string, place: SwitchPlace, on: boolean | null): Promise<void> {
  return change(service, {
    keys: [switchKey(service, place)],
    value: on,
    path: 'switches',
    body: { ...place, on },
    copy: (from, to) => writeSwitch(to, place, readSwitch(from, place)),
    failed(e) {
      const at = placeOf(place.machine, 'project' in place ? place.project : null)
      const text = texts.projectPluginNotSaved(whyOf(e))
      servicesState.problems.set(service, { text, until: null, at })
    },
  })
}

/** Settings of one service that go to the core together. */
interface Changed {
  /** One of each, in `servicesState.changes`. */
  keys: string[]
  value: Change['value']
  path: 'tools' | 'switches'
  body: unknown
  /** Copies these settings, and nothing else. */
  copy: (from: Service, to: Service) => void
  failed: (e: unknown) => void
}

function change(service: string, { keys, value, path, body, copy, failed }: Changed) {
  const { changes, problems } = servicesState
  const put = ++ticks
  const mine = epoch
  for (const key of keys) changes.set(key, { value, put })
  problems.delete(service)
  const send = async () => {
    if (mine !== epoch) return
    const asked = ++ticks
    try {
      const at = `/api/services/${encodeURIComponent(service)}/${path}`
      const res = await request('PUT', at, body, TIMEOUT_MS, REASONED)
      const now = (await res.json()) as Service
      if (mine === epoch) takeSet(now, copy, asked)
    } catch (e) {
      // Set again meanwhile, what became of this one no longer matters.
      const isLast = keys.some((key) => changes.get(key)?.put === put)
      if (mine === epoch && isLast) failed(e)
    }
    for (const key of keys) if (changes.get(key)?.put === put) changes.delete(key)
  }
  const done = (queues.get(service) ?? Promise.resolve()).then(send)
  queues.set(service, done)
  return done
}

/** Takes the answer to a change, asked for at `asked`. */
function takeSet(now: Service, copy: Changed['copy'], asked: number) {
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
  copy(now, list[at]!)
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

async function saveClientId(service: string, clientId: string) {
  const mine = epoch
  const path = `/api/services/${encodeURIComponent(service)}/app`
  const res = await request('PUT', path, { clientId }, TIMEOUT_MS, REASONED)
  const { app } = (await res.json()) as Service
  const shownService = serviceOf(service)
  if (mine === epoch && shownService) shownService.app = app
}

/** Opens the sign-in page of `service` in this tab. */
export async function connectService(service: string, clientId?: string): Promise<void> {
  const { busy, problems } = servicesState
  if (busy.has(service)) return
  const mine = epoch
  busy.add(service)
  problems.delete(service)
  problems.delete(UNKNOWN)
  let url: string
  try {
    if (clientId !== undefined && clientId !== serviceOf(service)?.app?.clientId) {
      await saveClientId(service, clientId)
      if (mine !== epoch) return
    }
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
