// The request to `/services/callback` carries no cookie (`SameSite=Strict`), so the page sends the
// code to the core itself. Until then it is only in memory: whoever has it could sign in with it.
import { reactive } from 'vue'
import { ApiError, type MachineId, reasonOf, request, SLOW_TIMEOUT_MS, TIMEOUT_MS } from './api'
import { onAgentEvent, onResync } from './events'
import { texts } from './texts'

export type ToolSetting = 'off' | 'ask' | 'allow'

export interface ServiceTool {
  name: string
  title: string | null
  description: string
  readOnly: boolean
  setting: ToolSetting
  unusable: 'badName' | 'sameName' | null
}

export interface ServiceSwitches {
  off: string[]
  projects: Record<string, Record<string, boolean>>
}

export type SwitchPlace = { machine: MachineId } & (
  | { agent: string }
  | { project: string; kind: string }
)

export interface Service {
  id: string
  name: string
  about: string
  signInHint: string | null
  app: { hint: string; clientId: string | null; hasSecret: boolean | null } | null
  state: 'off' | 'connected' | 'signInAgain'
  problem: string | null
  account: string | null
  sites: string[]
  listedAt: number | null
  listProblem: string | null
  tools: ServiceTool[]
  switches: Partial<Record<MachineId, ServiceSwitches>>
}

interface Change {
  value: ToolSetting | boolean | null
  put: number
}

interface Problem {
  text: string
  until: Service['state'] | null
  at: string | null
}

const fresh = () => ({
  list: null as Service[] | null,
  loadProblem: null as string | null,
  changes: new Map<string, Change>(),
  problems: new Map<string, Problem>(),
  busy: new Set<string>(),
  signingIn: null as { service: string } | null,
})

export const UNKNOWN = ''

export const servicesState = reactive(fresh())

const REASONED = { quiet: true, apiErrors: true }

let ticks = 0
let shown = 0
const answered = new Map<string, number>()
const queues = new Map<string, Promise<void>>()
let epoch = 0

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

export async function refreshServices(): Promise<void> {
  try {
    await request('POST', '/api/services/refresh', {}, TIMEOUT_MS, { quiet: true })
  } catch {
  }
}

const toolKey = (service: string, tool: string) => JSON.stringify([service, tool])

export function settingOf(service: string, tool: ServiceTool): ToolSetting {
  const change = servicesState.changes.get(toolKey(service, tool.name))
  return change ? (change.value as ToolSetting) : tool.setting
}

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

export function switchOf(service: Service, place: SwitchPlace): boolean | null {
  const change = servicesState.changes.get(switchKey(service.id, place))
  return change ? (change.value as boolean | null) : readSwitch(service, place)
}

export const isSwitching = (service: string, place: SwitchPlace) =>
  servicesState.changes.has(switchKey(service, place))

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

interface Changed {
  keys: string[]
  value: Change['value']
  path: 'tools' | 'switches'
  body: unknown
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
      const isLast = keys.some((key) => changes.get(key)?.put === put)
      if (mine === epoch && isLast) failed(e)
    }
    for (const key of keys) if (changes.get(key)?.put === put) changes.delete(key)
  }
  const done = (queues.get(service) ?? Promise.resolve()).then(send)
  queues.set(service, done)
  return done
}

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
  copy(now, list[at]!)
}

/** The page's own address, and leaving it; a test replaces them (jsdom cannot). */
export const browser = {
  origin: (): string => location.origin,
  open: (url: string): void => location.assign(url),
}

const SIGNING_IN_KEY = 'alweice-hub.signing-in-to'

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
  // The user can say no when asked whether to leave, and the browser tells nobody.
  const asked = (e: BeforeUnloadEvent) => {
    if (e.defaultPrevented) setTimeout(again)
  }
  // Back from the sign-in page, a browser can show this page as it was left.
  const shownAgain = (e: PageTransitionEvent) => {
    if (e.persisted) again()
  }
  // An answer without a page fires no event.
  const limit = setTimeout(again, SLOW_TIMEOUT_MS)
  window.navigation?.addEventListener('navigateerror', again)
  window.addEventListener('beforeunload', asked)
  window.addEventListener('pageshow', shownAgain)
}

export interface EnteredApp {
  clientId: string
  clientSecret?: string
}

async function saveApp(service: string, entered: EnteredApp) {
  const mine = epoch
  const path = `/api/services/${encodeURIComponent(service)}/app`
  const res = await request('PUT', path, entered, TIMEOUT_MS, REASONED)
  const { app } = (await res.json()) as Service
  const shownService = serviceOf(service)
  if (mine === epoch && shownService) shownService.app = app
}

export async function connectService(
  service: string,
  entered?: EnteredApp,
  onSaved?: () => void,
): Promise<void> {
  const { busy, problems } = servicesState
  if (busy.has(service)) return
  const mine = epoch
  busy.add(service)
  problems.delete(service)
  problems.delete(UNKNOWN)
  let url: string
  try {
    const isNew =
      entered?.clientId !== serviceOf(service)?.app?.clientId || entered?.clientSecret !== undefined
    if (entered && isNew) {
      await saveApp(service, entered)
      if (mine !== epoch) return
      onSaved?.()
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
  }
  whenNotLeft(() => busy.delete(service))
  browser.open(url)
}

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

type Answer = { state: string; iss?: string } & ({ code: string } | { error: string; errorDescription?: string })
let cameBack: { answer: Answer | null } | null = null

export function keepAnswer(query: Record<string, unknown>): void {
  const { state, code, error, error_description: errorDescription, iss } = query
  let answer: Answer | null = null
  if (typeof state === 'string') {
    if (typeof error === 'string') {
      answer = { state, error }
      if (typeof errorDescription === 'string') answer.errorDescription = errorDescription
    } else if (typeof code === 'string') {
      answer = { state, code }
    }
  }
  if (answer && typeof iss === 'string') answer.iss = iss
  cameBack = { answer }
}

function takeSigningIn(): string {
  try {
    const service = sessionStorage.getItem(SIGNING_IN_KEY)
    sessionStorage.removeItem(SIGNING_IN_KEY)
    return service ?? UNKNOWN
  } catch {
    return UNKNOWN
  }
}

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
    if (!(e instanceof ApiError && e.code === 'SIGN_IN_CANCELLED')) failed(service, e, 'connected')
  }
  if (mine === epoch) servicesState.signingIn = null
}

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

export function resetServices(): void {
  epoch++
  cameBack = null
  answered.clear()
  queues.clear()
  Object.assign(servicesState, fresh())
}
