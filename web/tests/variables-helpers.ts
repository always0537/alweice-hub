// The variables of a machine's agents (PRD-68), as the tests of them share: a core that keeps them, so
// that what is saved or deleted is in the next list. Anything but its four routes goes to the
// `fetch` that was there.
import { vi } from 'vitest'
import type { Variable, VariableAgent, VariableValue } from '../src/variables'
import { calls, error, lastSocket } from './harness'

export type Route = 'list' | 'value' | 'set' | 'remove'
type Reply = { status: number; body?: unknown } | 'network-error' | 'pending'

const ROUTES: Record<string, Route> = {
  'GET /api/variables': 'list',
  'POST /api/variables/value': 'value',
  'PUT /api/variables': 'set',
  'POST /api/variables/remove': 'remove',
}

export const agentOf = (id: string, over: Partial<VariableAgent> = {}): VariableAgent => ({
  id,
  name: id.toLowerCase(),
  terminal: true,
  error: null,
  ...over,
})

export function fakeVariables(
  agents: VariableAgent[] = [],
  values: VariableValue[] = [],
  m = 'local',
) {
  const base = m === 'local' ? '' : `/api/machines/${m}`
  let kept = [...values]
  let failed: { agent: string; message: string }[] = []
  const failures = new Map<Route, Reply>()
  const gates = new Map<Route, Promise<void>>()
  /** The changes that are made, but whose answers are lost. */
  let isLosing = false

  const isIt = (x: { name: string; agent: string | null }) => (y: VariableValue) =>
    y.name === x.name && y.agent === x.agent
  const put = (item: VariableValue) => {
    kept = [...kept.filter((one) => !isIt(item)(one)), item]
  }
  function listing(): { variables: Variable[]; agents: VariableAgent[] } {
    const names = [...new Set(kept.map(({ name }) => name))].sort()
    const variables = names.map((name) => {
      const has = (agent: string | null) => kept.some(isIt({ name, agent }))
      return { name, shared: has(null), own: agents.map(({ id }) => id).filter(has) }
    })
    return { variables, agents: agents.map((agent) => ({ ...agent })) }
  }

  function answer(route: Route, body: any): Reply {
    const ok = (more = {}) => ({ status: 200, body: { ...listing(), ...more } })
    if (route === 'value') {
      const found = kept.find(isIt(body))
      if (!found) return error(404, 'NOT_FOUND', 'This variable has no such value.')
      return { status: 200, body: { value: found.value } }
    }
    if (route === 'set') body.set.forEach(put)
    if (route === 'remove') {
      if (failed.length > 0) return ok({ failed })
      kept = kept.filter(
        (one) => one.name !== body.name || (body.agent !== null && one.agent !== body.agent),
      )
      return ok({ failed: [] })
    }
    return ok()
  }

  const before = globalThis.fetch
  vi.stubGlobal('fetch', async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? 'GET'
    const body = init.body as string | undefined
    const route = path.startsWith(`${base}/api/`)
      ? ROUTES[`${method} ${path.slice(base.length)}`]
      : undefined
    if (!route) return before(path, init)
    calls.push({ method, path, headers: init.headers as Record<string, string>, body })
    // As things are now, whenever the answer comes.
    let reply = failures.get(route) ?? answer(route, body && JSON.parse(body))
    if (isLosing && route !== 'list') reply = 'network-error'
    await gates.get(route)
    if (reply === 'pending') return new Promise(() => {})
    if (reply === 'network-error') throw new TypeError('Failed to fetch')
    return new Response(JSON.stringify(reply.body), { status: reply.status })
  })

  return {
    /** The bodies sent to `route`, oldest first. */
    sent: (route: Route) =>
      calls
        .filter(
          ({ method, path }) =>
            path.startsWith(`${base}/api/`) && ROUTES[`${method} ${path.slice(base.length)}`] === route,
        )
        .map(({ body }) => (body === undefined ? undefined : JSON.parse(body))),
    values: () => kept,
    /** Someone else saves. */
    put,
    /** Someone else deletes the whole variable. */
    drop: (name: string) => void (kept = kept.filter((one) => one.name !== name)),
    change(id: string, over: Partial<VariableAgent>) {
      Object.assign(agents.find((agent) => agent.id === id)!, over)
    },
    removeAgent(id: string) {
      agents.splice(agents.findIndex((agent) => agent.id === id), 1)
      kept = kept.filter((one) => one.agent !== id)
    },
    /** What every request to `route` comes to, until it is `null`. */
    fail(route: Route, reply: Reply | null) {
      if (reply) failures.set(route, reply)
      else failures.delete(route)
    },
    /** The agents whose settings nothing can be deleted from. */
    failRemovals: (...agents: { agent: string; message: string }[]) => void (failed = agents),
    loseAnswers: (on: boolean) => void (isLosing = on),
    /** The answers of `route` wait until the function returned is called. */
    hold(route: Route) {
      let open!: () => void
      gates.set(route, new Promise<void>((resolve) => (open = resolve)))
      return () => {
        gates.delete(route)
        open()
      }
    },
  }
}

let seq = 0
export function variablesChanged(machine = 'local') {
  const event = { machine, seq: ++seq, type: 'variables.changed', session: null, data: {} }
  lastSocket().serverSend(event)
}
export function resync(machine = 'local') {
  const what = machine === 'local' ? { type: 'resync' } : { type: 'machine.resync' }
  lastSocket().serverSend({ machine: 'local', seq: ++seq, ...what, session: null, data: { id: machine } })
}
