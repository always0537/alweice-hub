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

const fresh = () => ({
  /** As last read; `null` until then. */
  list: null as Service[] | null,
  /** Why the last reading failed. */
  loadProblem: null as string | null,
})

export const servicesState = reactive(fresh())

let ticks = 0
/** When the reading shown was asked for: an older one that answers late is dropped. */
let shown = 0
/** Changes on signing out: what was asked before is nobody's. */
let epoch = 0

/** What to say of a call that failed. */
function reasonOf(e: unknown): string {
  return e instanceof ApiError && e.message !== '' ? e.message : texts.hubUnreachable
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
    problem = reasonOf(e)
  }
  if (mine !== epoch || asked < shown) return
  shown = asked
  servicesState.loadProblem = problem
  if (list) servicesState.list = list
}

/** Has the core ask the services for their tools; what is new comes with `services.changed`. */
export async function refreshServices(): Promise<void> {
  try {
    await request('POST', '/api/services/refresh', {}, TIMEOUT_MS, { quiet: true })
  } catch {
    // The page shows the tools read last.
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
  Object.assign(servicesState, fresh())
}
