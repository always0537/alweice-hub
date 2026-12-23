// The sign-ins to the agents' accounts (PRD-45), as Agent settings shows them. While Agent settings
// is open, its machine's core is asked every second as long as one goes on (ADR-45-2: no events);
// what is shown is the last answer, but for what no answer can tell: the machine was lost, its Hub
// started again, the agent was removed.
//
// Kept outside the dialog, as locking and "Can't reach" unmount it: a sign-in goes on in the core
// meanwhile, and is shown again after. Only signing out forgets (`resetSignIns`, called by App.vue
// and not by `resetSessions`, which also runs on locking). In memory only: the link and the code
// let whoever has them sign in.

import { reactive } from 'vue'
import {
  ApiError,
  cancelAgentSignIn,
  listSignIns,
  sendSignInCode,
  startAgentSignIn,
  type Agent,
  type AgentSignIn,
  type AgentSignIns,
  type MachineId,
  type SignInState,
} from './api'
import type { texts } from './texts'

/** How long after an answer the core is asked again. */
export const ASK_MS = 1000
/** This many `MACHINE_UNREACHABLE` in a row mean the machine is lost. */
export const MISSES = 5

export type SignInFailure = keyof typeof texts.signInReason

/** What an agent's row shows of its sign-in. */
export interface SignInView {
  state: Exclude<SignInState, 'cancelled'>
  url: string | null
  code: string | null
  incomplete: boolean
  /** Why it `failed`. */
  reason: SignInFailure | null
}

/** An agent removed while it was being signed in to. */
export interface RemovedAgent {
  agentId: string
  name: string
}

interface Row {
  /** `null` until the core said it, also of one that failed to start. */
  attempt: string | null
  /** The core's run it was last seen in. */
  run: string | null
  /**
   * `starting`: the core has not answered yet. `going`: asked about every second. `gone`: the
   * core has it no more; the next list of agents says whether its agent was removed.
   */
  phase: 'starting' | 'going' | 'gone' | 'over'
  /** A failure this page tells, shown instead of `answer`. */
  said: 'lost' | 'restarted' | 'stopped' | null
  answer: AgentSignIn | null
  /** The core refused the code sent last; its answers do not say so. */
  refused: boolean
  /** Cancel was pressed while `starting`. */
  cancel: boolean
  /** When it was started, found or became `gone`: a list of agents asked for earlier says nothing. */
  since: number
}

interface MachineSignIns {
  /** The run the core named last. */
  run: string | null
  rows: Map<string, Row>
  /** Every agent's name as last read, also of those removed since. */
  names: Map<string, string>
  /** The attempts not to show (again): results seen, and those of removed agents. */
  seen: Set<string>
  removed: RemovedAgent[]
}

interface Watcher {
  /** Asks at once, or right after the question under way. */
  askNow(): void
  /** Drops the answer under way, sent before something this page just did, and asks on. */
  changed(): void
  reload(): void
  stop(): void
}

const machines = reactive(new Map<MachineId, MachineSignIns>())
const watchers = new Map<MachineId, Watcher>()

let ticks = 0

function signInsOf(m: MachineId): MachineSignIns {
  let st = machines.get(m)
  if (!st) {
    machines.set(m, {
      run: null,
      rows: new Map(),
      names: new Map(),
      seen: new Set(),
      removed: [],
    })
    st = machines.get(m)!
  }
  return st
}

const isOver = (state: SignInState) =>
  state === 'succeeded' || state === 'cancelled' || state === 'timed_out' || state === 'failed'

const isCancelled = (row: Row) => row.said === null && row.answer?.state === 'cancelled'

const rowOf = (over: Partial<Row>): Row => ({
  attempt: null,
  run: null,
  phase: 'starting',
  said: null,
  answer: null,
  refused: false,
  cancel: false,
  since: ++ticks,
  ...over,
})

/** What the row of agent `id` on machine `m` shows; `null`: no sign-in. */
export function signInOf(m: MachineId, id: string): SignInView | null {
  const row = machines.get(m)?.rows.get(id)
  if (!row) return null
  const view = { url: null, code: null, incomplete: false, reason: null }
  if (row.phase === 'starting') return { ...view, state: 'starting' }
  if (row.said) return { ...view, state: 'failed', reason: row.said }
  const a = row.answer
  if (!a || a.state === 'cancelled') return null
  return {
    state: a.state,
    url: a.url,
    code: a.code,
    incomplete: a.state === 'paste_code' && (a.incomplete || row.refused),
    reason: a.state === 'failed' ? (a.reason ?? 'stopped') : null,
  }
}

/** The agents of machine `m` removed while being signed in to, until Agent settings is closed. */
export function removedAgents(m: MachineId): readonly RemovedAgent[] {
  return machines.get(m)?.removed ?? []
}

/** Takes the core's answer; whether the agents are to be read again. */
function take(st: MachineSignIns, list: AgentSignIns): boolean {
  let reload = false
  st.run = list.run
  const kept = new Map(list.signIns.map((s) => [s.agentId, s.attempt]))
  for (const [id, row] of [...st.rows]) {
    if (row.phase !== 'going' || kept.get(id) === row.attempt) continue
    if (isCancelled(row)) {
      st.rows.delete(id)
      continue
    }
    if (row.said === null && row.run !== list.run) row.said = 'restarted'
    row.phase = 'gone'
    row.answer = null
    row.since = ++ticks
    reload = true
  }
  for (const s of list.signIns) {
    if (st.seen.has(s.attempt)) continue
    const row = st.rows.get(s.agentId)
    if (row && row.attempt === s.attempt) {
      if (row.phase !== 'going') continue
      row.run = list.run
      if (isOver(s.state)) row.phase = 'over'
      // Lost, its link is not used any more, even once the machine is back: only having got
      // through changes what is said.
      if (row.said === 'lost' && s.state !== 'succeeded') continue
      row.said = null
      row.answer = s
      if (s.state !== 'paste_code') row.refused = false
    } else {
      // One without an attempt is being started, or just failed to: `s` is an older one.
      if ((row && row.attempt === null) || s.state === 'cancelled') continue
      const phase = isOver(s.state) ? 'over' : 'going'
      st.rows.set(s.agentId, rowOf({ attempt: s.attempt, run: list.run, phase, answer: s }))
    }
    if (s.state === 'succeeded') reload = true
  }
  return reload
}

/** Whether an error says that the machine is not there: `once` is enough, or it has to go on. */
function lostBy(e: unknown): 'once' | 'often' | null {
  if (!(e instanceof ApiError)) return null
  switch (e.code) {
    case 'MACHINE_OFFLINE':
    case 'MACHINE_INCOMPATIBLE':
    case 'MACHINE_NOT_FOUND':
      return 'once'
    case 'MACHINE_UNREACHABLE':
      return 'often'
    default:
      return null
  }
}

function lose(st: MachineSignIns) {
  for (const [id, row] of [...st.rows]) {
    if (row.phase !== 'going') continue
    if (isCancelled(row)) st.rows.delete(id)
    else row.said = 'lost'
  }
}

/**
 * Follows the sign-ins of machine `m` while its Agent settings is open; `reload` reads its agents
 * again. Returns how to stop: `closed` when the user closed Agent settings, which forgets the
 * results seen, and not when it is only hidden (locked, "Can't reach").
 */
export function watchSignIns(m: MachineId, reload: () => void): (closed: boolean) => void {
  watchers.get(m)?.stop()
  const st = signInsOf(m)
  let timer: ReturnType<typeof setTimeout> | undefined
  let stopped = false
  let asking = false
  let again = false
  let answered = false
  let misses = 0
  // Bumped when this page changed something: an answer asked for earlier does not know of it.
  let changes = 0

  const goesOn = () => [...st.rows.values()].some((row) => row.phase === 'going')

  function askLater(always = false) {
    clearTimeout(timer)
    timer = setTimeout(() => {
      timer = undefined
      // An agent found removed meanwhile may have been the last one signed in to.
      if (always || goesOn()) void ask()
    }, ASK_MS)
  }

  async function ask() {
    clearTimeout(timer)
    timer = undefined
    if (asking) {
      again = true
      return
    }
    asking = true
    const mine = changes
    let list: AgentSignIns | null = null
    let error: unknown = null
    try {
      list = await listSignIns(m)
    } catch (e) {
      error = e
    }
    asking = false
    if (stopped) return
    let retry = false
    if (mine === changes) {
      if (list) {
        answered = true
        misses = 0
        if (take(st, list)) reload()
      } else {
        const lost = lostBy(error)
        if (lost === 'often') misses++
        if (lost === 'once' || misses >= MISSES) lose(st)
        // Nothing is known yet: there may be one going on.
        retry =
          !answered && (lost === 'often' ? misses < MISSES : !(error instanceof ApiError))
      }
    }
    if (again) {
      again = false
      void ask()
    } else if (retry || goesOn()) {
      askLater(retry)
    }
  }

  const watcher: Watcher = {
    askNow: () => {
      changes++
      void ask()
    },
    changed: () => {
      changes++
      if (!asking && timer === undefined && goesOn()) askLater()
    },
    reload,
    stop: () => {
      stopped = true
      clearTimeout(timer)
      if (watchers.get(m) === watcher) watchers.delete(m)
    },
  }
  watchers.set(m, watcher)
  void ask()

  return (closed) => {
    watcher.stop()
    if (!closed) return
    st.removed = []
    for (const [id, row] of [...st.rows]) {
      // Not shown yet: its agent's row was not there.
      if (!st.names.has(id)) continue
      if (row.phase === 'over' && row.attempt !== null) st.seen.add(row.attempt)
      if (row.phase === 'over' || row.phase === 'gone' || row.said) st.rows.delete(id)
    }
  }
}

/** Signs in to agent `id`, or tries again. */
export async function startSignIn(m: MachineId, id: string): Promise<void> {
  const st = signInsOf(m)
  const before = st.rows.get(id)
  if (before?.phase === 'starting') return
  if (before?.phase === 'going' && before.said === null && !isCancelled(before)) return
  // The core keeps the old result when the new one cannot start: it was seen.
  if (before?.phase === 'over' && before.attempt !== null) st.seen.add(before.attempt)
  st.rows.set(id, rowOf({}))
  const row = st.rows.get(id)!
  // Signed out meanwhile: whatever comes back is nobody's.
  const forgotten = () => machines.get(m) !== st
  const restore = () => {
    if (before) st.rows.set(id, before)
    else st.rows.delete(id)
    watchers.get(m)?.changed()
  }

  if (before?.said === 'lost' && before.attempt !== null) {
    // Without this the core would go on with the old link (PRD-45 decision 11).
    try {
      await cancelAgentSignIn(id, before.attempt, m)
    } catch {
      if (!forgotten()) restore()
      return
    }
    if (forgotten()) return
  }

  let answer: AgentSignIn
  try {
    answer = await startAgentSignIn(id, m)
  } catch (e) {
    if (forgotten()) return
    if (!(e instanceof ApiError) || e.status === 401 || e.status === 423) return restore()
    if (e.code === 'CANNOT_SIGN_IN' || e.code === 'NOT_FOUND') {
      if (e.code === 'NOT_FOUND' && before?.said === 'lost' && before.phase !== 'over') {
        // The agents read next say that it was removed.
        st.rows.set(id, { ...before, phase: 'gone', said: null, answer: null })
      } else {
        st.rows.delete(id)
      }
      watchers.get(m)?.reload()
      return
    }
    row.phase = 'over'
    row.said = lostBy(e) ? 'lost' : 'stopped'
    return
  }
  if (forgotten()) return
  row.attempt = answer.attempt
  row.run = st.run
  row.answer = answer
  row.phase = 'going'
  row.since = ++ticks
  watchers.get(m)?.changed()
  if (row.cancel) await cancelSignIn(m, id)
}

/** The row of agent `id` that goes on, and its attempt. */
function goingOn(m: MachineId, id: string) {
  const row = machines.get(m)?.rows.get(id)
  if (!row || row.phase !== 'going' || row.said || !row.answer || row.attempt === null) return null
  return { row, attempt: row.attempt, answer: row.answer }
}

/** Shows what the core will answer from now on, and asks it. */
function assume(m: MachineId, id: string, attempt: string, state: SignInState) {
  const now = goingOn(m, id)
  if (now?.attempt === attempt && !isOver(now.answer.state)) {
    now.row.answer = { ...now.answer, state, url: null, code: null, incomplete: false }
    now.row.refused = false
  }
  watchers.get(m)?.askNow()
}

/**
 * Sends the code pasted for agent `id`. `unanswered`: nothing is known of it, so what was typed
 * stays; `refused`: it cannot be a whole code.
 */
export async function submitCode(
  m: MachineId,
  id: string,
  code: string,
): Promise<'taken' | 'refused' | 'unanswered'> {
  const now = goingOn(m, id)
  if (!now) return 'unanswered'
  const { row, attempt } = now
  row.refused = false
  try {
    await sendSignInCode(id, attempt, code, m)
  } catch (e) {
    if (!(e instanceof ApiError)) return 'unanswered'
    if (e.code === 'BAD_REQUEST') {
      row.refused = true
      return 'refused'
    }
    if (e.code === 'SIGN_IN_CHANGED') {
      watchers.get(m)?.askNow()
      return 'taken'
    }
    if (e.code === 'NOT_FOUND') watchers.get(m)?.reload()
    return 'unanswered'
  }
  assume(m, id, attempt, 'checking')
  return 'taken'
}

/** Cancels the sign-in of agent `id`. When the core cannot be asked it goes on, and is shown so. */
export async function cancelSignIn(m: MachineId, id: string): Promise<void> {
  const row = machines.get(m)?.rows.get(id)
  if (row?.phase === 'starting') {
    row.cancel = true
    return
  }
  const now = goingOn(m, id)
  if (!now) return
  try {
    await cancelAgentSignIn(id, now.attempt, m)
  } catch (e) {
    if (e instanceof ApiError && e.code === 'NOT_FOUND') watchers.get(m)?.reload()
    return
  }
  assume(m, id, now.attempt, 'cancelled')
}

/** Notes that machine `m`'s agents are being asked for; what to give `agentsRead`. */
export function agentsAsked(): number {
  return ++ticks
}

/** Takes the agents of machine `m`, asked for at `asked`: their names, and who was removed. */
export function agentsRead(m: MachineId, agents: readonly Agent[], asked: number): void {
  const st = signInsOf(m)
  const there = new Set(agents.map((a) => a.id))
  for (const [id, row] of [...st.rows]) {
    if ((row.phase !== 'going' && row.phase !== 'gone') || row.since > asked) continue
    if (there.has(id)) {
      if (row.phase === 'going') continue
      if (row.said) row.phase = 'over'
      else st.rows.delete(id)
      continue
    }
    const name = st.names.get(id)
    if (name !== undefined && !isCancelled(row)) st.removed.push({ agentId: id, name })
    if (row.attempt !== null) st.seen.add(row.attempt)
    st.rows.delete(id)
  }
  for (const a of agents) st.names.set(a.id, a.name)
}

/** Forgets every sign-in, as on signing out. */
export function resetSignIns(): void {
  for (const watcher of [...watchers.values()]) watcher.stop()
  machines.clear()
}
