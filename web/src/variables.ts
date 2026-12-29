// The environment variables of a machine's agents (PRD-68), as the Variables page of Settings shows
// and changes them. The list has no values: one is asked for only to be shown (`valueOf`), and is
// kept nowhere here.
//
// A read and a write can cross: one sent before a write was over is dropped and made again, so that
// what was there before never comes back on screen.
import { onScopeDispose, reactive } from 'vue'
import {
  ApiError,
  isAnswered,
  type MachineId,
  reasonOf,
  request,
  SLOW_TIMEOUT_MS,
} from './api'
import { onAgentEvent, onMachineResync, onResync } from './events'
import { timeoutOf } from './files/api'
import { texts } from './texts'

export interface Variable {
  name: string
  shared: boolean
  /** The ids of the agents with a value of their own. */
  own: string[]
}

export interface VariableAgent {
  id: string
  name: string
  /** Whether one started in a terminal has the variables too. */
  terminal: boolean
  /** Why its settings could not be changed the last time. */
  error: string | null
}

/** `agent`: `null` is the shared value. */
export interface VariableValue {
  name: string
  agent: string | null
  value: string
}

export interface Variables {
  readonly variables: readonly Variable[]
  readonly agents: readonly VariableAgent[]
  /** Until the first answer. */
  readonly loading: boolean
  /** Why there is no list. */
  readonly loadError: string | null
  /** A save or a deletion goes on. */
  readonly busy: boolean
  retry(): void
  /** Saves all of them or none; the sentence that says why not. */
  set(items: VariableValue[]): Promise<string | null>
  /** Deletes the whole variable (`null`) or the agent's own value; the sentence that says why not. */
  remove(name: string, agent: string | null): Promise<string | null>
  valueOf(name: string, agent: string | null): Promise<{ value: string } | { error: string }>
}

interface Listing {
  variables: Variable[]
  agents: VariableAgent[]
}

/** Calls `listener` when the variables of `m` may have changed, until the scope it is in ends. */
export function onVariablesChanged(m: MachineId, listener: () => void): void {
  const stops = [
    onResync(listener),
    onAgentEvent((e) => {
      if (e.machine === m && e.type === 'variables.changed') listener()
    }),
    onMachineResync((id) => {
      if (id === m) listener()
    }),
  ]
  onScopeDispose(() => stops.forEach((stop) => stop()))
}

/** The variables of `m`, followed until the scope this is called in ends. */
export function useVariables(m: MachineId): Variables {
  const state = reactive({
    variables: [] as Variable[],
    agents: [] as VariableAgent[],
    loaded: false,
    loadError: null as string | null,
    writing: 0,
  })
  /** Goes up as each write ends. */
  let writes = 0
  /** Goes up as each list is put on screen. */
  let shown = 0
  let isReading = false
  let isAskedAgain = false
  let isGone = false
  onScopeDispose(() => (isGone = true))

  const send = (method: string, path: string, body?: unknown, timeoutMs = timeoutOf(m)) =>
    request(method, path, body, timeoutMs, { machine: m, quiet: true, apiErrors: true })

  function show({ variables, agents }: Listing) {
    shown++
    Object.assign(state, { variables, agents, loaded: true, loadError: null })
  }

  /** One reading at a time: asked for during one, once more after it. */
  async function read() {
    isAskedAgain = true
    if (isReading) return
    isReading = true
    while (isAskedAgain && !isGone) {
      isAskedAgain = false
      const before = writes
      try {
        const listing = (await (await send('GET', '/api/variables')).json()) as Listing
        if (isGone) break
        if (before === writes) show(listing)
        else isAskedAgain = true
      } catch (e) {
        if (!state.loaded) state.loadError = reasonOf(e)
      }
    }
    isReading = false
  }

  /** Sends a change, whose answer is the new list; what `failure` makes of an error. */
  async function write<T extends Listing>(
    method: string,
    path: string,
    body: unknown,
    failure: (e: unknown) => string,
  ): Promise<T | string> {
    const before = shown
    state.writing++
    try {
      const res = await send(method, path, body, SLOW_TIMEOUT_MS)
      const answer = (await res.json()) as T
      writes++
      // A list put on screen meanwhile can be a later one than this.
      const isLatest = shown === before
      show(answer)
      if (!isLatest) void read()
      return answer
    } catch (e) {
      writes++
      if (!isAnswered(e)) void read()
      return failure(e)
    } finally {
      state.writing--
    }
  }

  onVariablesChanged(m, () => void read())
  void read()

  return {
    get variables() {
      return state.variables
    },
    get agents() {
      return state.agents
    },
    get loading() {
      return !state.loaded && state.loadError === null
    },
    get loadError() {
      return state.loadError
    },
    get busy() {
      return state.writing > 0
    },
    retry() {
      state.loadError = null
      void read()
    },
    async set(items) {
      const answer = await write('PUT', '/api/variables', { set: items }, (e) =>
        e instanceof ApiError && e.status === 413
          ? texts.variablesTooBig
          : texts.variableNotSaved(reasonOf(e)),
      )
      return typeof answer === 'string' ? answer : null
    },
    async remove(name, agent) {
      const answer = await write<Listing & { failed: { agent: string; message: string }[] }>(
        'POST',
        '/api/variables/remove',
        { name, agent },
        (e) => texts.variableNotDeleted(reasonOf(e)),
      )
      if (typeof answer === 'string') return answer
      if (answer.failed.length === 0) return null
      const nameOf = (id: string) => answer.agents.find((one) => one.id === id)?.name ?? id
      return answer.failed
        .map(({ agent, message }) => texts.variableNotDeletedFrom(nameOf(agent), message))
        .join('\n')
    },
    async valueOf(name, agent) {
      try {
        const res = await send('POST', '/api/variables/value', { name, agent })
        return { value: ((await res.json()) as { value: string }).value }
      } catch (e) {
        return { error: reasonOf(e) }
      }
    },
  }
}

/** The most UTF-16 units of a name and its value together: the core refuses more. */
const MAX_LENGTH = 32_000

export const linesOf = (text: string) => text.split(/\r?\n/)

function problemOf(name: string, value: string): string | null {
  if (name === '') return texts.noVariableName
  if (/[\0\r]/.test(name) || value.includes('\0')) return texts.badVariableCharacter
  if (name.length + value.length > MAX_LENGTH) return texts.variableTooLong
  return null
}

/**
 * The variables in `text`, a `NAME=value` on each line, and the lines (from 1) that are none. The
 * core saves all it is sent or nothing, so what it would refuse is a problem here.
 */
export function readLines(text: string): {
  items: { name: string; value: string }[]
  problems: { line: number; reason: string }[]
} {
  const values = new Map<string, string>()
  const problems: { line: number; reason: string }[] = []
  linesOf(text).forEach((line, i) => {
    const start = line.trimStart()
    if (start === '' || start.startsWith('#')) return
    const at = line.indexOf('=')
    const name = line.slice(0, at).trim()
    const value = line.slice(at + 1)
    const reason = at < 0 ? texts.noEqualsSign : problemOf(name, value)
    if (reason === null) values.set(name, value)
    else problems.push({ line: i + 1, reason })
  })
  return { items: Array.from(values, ([name, value]) => ({ name, value })), problems }
}
