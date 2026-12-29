// The outside services the Hub gives its agents tools of (PRD-72), as Settings shows them. Each
// Hub has its own, so only this machine's core is asked. Every request is `quiet`: a service that
// is slow, or a core that is, must not put "Can't reach" in place of the whole page.
//
// Kept outside the dialog, as locking and closing it unmount it.
import { reactive } from 'vue'
import { ApiError, request, TIMEOUT_MS } from './api'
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

const fresh = () => ({
  /** As last read; `null` until then. */
  list: null as Service[] | null,
  /** Why the last reading failed. */
  loadProblem: null as string | null,
  /** By service and tool (`changeKey`): shown instead of what was read. */
  changes: new Map<string, Change>(),
  /** Why the last thing done with a service did not work, by its id. */
  problems: new Map<string, string>(),
})

export const servicesState = reactive(fresh())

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
function reasonOf(e: unknown): string {
  return e instanceof ApiError && e.message !== '' ? e.message : texts.hubUnreachable
}

const serviceOf = (id: string) => servicesState.list?.find((s) => s.id === id)

export async function loadServices(): Promise<void> {
  const asked = ++ticks
  const mine = epoch
  let list: Service[] | null = null
  let problem: string | null = null
  try {
    const res = await request('GET', '/api/services', undefined, TIMEOUT_MS, { quiet: true })
    list = ((await res.json()) as { services: Service[] }).services
  } catch (e) {
    problem = reasonOf(e)
  }
  if (mine !== epoch || asked < shown) return
  shown = asked
  servicesState.loadProblem = problem
  if (!list) return
  servicesState.list = list.map((s) =>
    asked < (answered.get(s.id) ?? 0) ? (serviceOf(s.id) ?? s) : s,
  )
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
      const options = { quiet: true, apiErrors: true }
      const res = await request('PUT', path, { set }, TIMEOUT_MS, options)
      const now = (await res.json()) as Service
      if (mine === epoch) takeSet(now, tools, asked)
    } catch (e) {
      if (mine === epoch) problems.set(service, reasonOf(e))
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
    return
  }
  // Read again meanwhile, which can say more than this answer: only the settings are news.
  for (const tool of list[at]!.tools) {
    if (!tools.includes(tool.name)) continue
    tool.setting = now.tools.find((t) => t.name === tool.name)?.setting ?? tool.setting
  }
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
  answered.clear()
  queues.clear()
  Object.assign(servicesState, fresh())
}
