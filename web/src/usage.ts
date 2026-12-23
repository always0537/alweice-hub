// The agents' quota (PRD-17) of every machine (PRD-34): each core's snapshot (`GET /api/quotas`,
// another machine's through `/api/machines/<m>/api/quotas`) and its `agent.quota` events, the
// order of the kinds, and the pure functions that turn them into what the usage panel shows.
// Loaded with the session lists (sessions.ts calls `loadQuotas` and `resetUsage`); this file does
// not import sessions.ts.
//
// Everything is kept by machine, then by agent id: two machines may have agents with the same
// id. A snapshot carries the `seq` it includes, as a session list does, and each machine counts
// `seq` on its own (ADR-33-2): an event no newer than its own machine's snapshot is already in it
// and is dropped. Events that come while a machine's snapshot loads are applied at once and
// kept; once the snapshot arrives it replaces that machine's quotas, and those newer than it are
// applied again, so none is lost. The order of the kinds is only this machine's: a compatible
// Hub has the same kinds.
//
// Another machine is read with the lists, on its `machine.resync`, and when it turns connected
// and compatible (`noteMachineStates`); the last two also forget its e-mails, for the panel to
// ask them anew.
//
// Each agent's account e-mail, asked once a page for every row of every machine that is connected
// and compatible, drawn or not: the blocks of one account on two machines are merged by it.
// Asking may fail (the machine went offline): that is kept as no e-mail, while `lastEmails` keeps
// the last one read, so a merged block stays one while a machine is away. An agent signed in to
// (`agent.account`, PRD-45) may be another account's now: its machine's are asked anew, and its
// own last one goes too. Signing out forgets them.
//
// And whether the usage panel is open, kept in this browser's localStorage.

import { reactive } from 'vue'
import {
  getAgentAccount,
  getQuotas,
  listKinds,
  type Agent,
  type AgentQuota,
  type MachineId,
  type QuotaError,
  type QuotaWindow,
  type Session,
} from './api'
import { onAgentEvent, onMachineResync, type AgentEvent } from './events'
import { levelOfBp, percentOfBp, type UsageLevel } from './format'
import { machineReady, machinesState } from './machines'
import { texts } from './texts'

/** Something kept of each machine, by its id. */
export type ByMachine<T> = Partial<Record<MachineId, T>>

export const usageState = reactive({
  /** The last quota known of each agent, by machine, then agent id. */
  quotas: {} as ByMachine<Record<string, AgentQuota>>,
  /** The kinds of agent in this core's order (`GET /api/agent-kinds`). */
  kinds: [] as string[],
  /**
   * Each agent's account e-mail, by machine, then agent id: no key, not asked yet this page;
   * `null`, asked and there is none (or asking failed). Always replaced by a new object, never
   * changed inside: the panel watches this object to ask again.
   */
  emails: {} as ByMachine<Record<string, string | null>>,
  /** Each agent's e-mail as last read (asking failed since or not), by machine, then agent id. */
  lastEmails: {} as ByMachine<Record<string, string | null>>,
})

/** What is kept about one machine's snapshot besides the quotas. */
interface QuotaMeta {
  /** Bumped on every load, so an answer that arrives late is dropped. */
  generation: number
  /** The `seq` of the last event the snapshot includes. */
  quotaSeq: number
  /** The quota events received while a snapshot loads. */
  whileLoading: AgentEvent[] | null
}

// By machine. Forgetting a machine (or signing out) drops its loads under way.
const metas = new Map<MachineId, QuotaMeta>()
// The e-mails' own counterpart of `generation`, bumped only on sign-out: `loadQuotas` bumps
// `generation` on every resync, which would drop an e-mail answered meanwhile.
let emailGeneration = 0
// The agent ids whose e-mail is being asked, by machine. Forgetting a machine's e-mails puts a
// new set in place, so an answer asked before is dropped and the agent can be asked again.
const asking = new Map<MachineId, Set<string>>()
// Whether each other machine was connected and compatible when last looked at.
const wasReady = new Map<MachineId, boolean>()

function metaOf(m: MachineId): QuotaMeta {
  let meta = metas.get(m)
  if (!meta) {
    meta = { generation: 0, quotaSeq: 0, whileLoading: null }
    metas.set(m, meta)
  }
  return meta
}

function askingOf(m: MachineId): Set<string> {
  let set = asking.get(m)
  if (!set) asking.set(m, (set = new Set()))
  return set
}

/**
 * Loads the snapshot of every agent's quota of machine `m`, and for this machine the order of
 * the kinds. Resolves to the snapshot's `seq` once it is applied; to `null` when it failed (this
 * machine's failure is shown by the API layer), or a newer load, forgetting the machine or a
 * sign-out took its place. Each part keeps what it had when its read fails.
 */
export async function loadQuotas(m: MachineId = 'local'): Promise<number | null> {
  const meta = metaOf(m)
  const mine = ++meta.generation
  meta.whileLoading = []
  const late = () => metas.get(m) !== meta || mine !== meta.generation
  const [list] = await Promise.all([
    getQuotas(m).catch(() => null),
    m !== 'local'
      ? null
      : listKinds().then(
          (kinds) => {
            if (!late()) usageState.kinds = kinds.map((k) => k.kind)
          },
          () => {},
        ),
  ])
  if (late()) return null
  const missed = meta.whileLoading ?? []
  meta.whileLoading = null
  if (list === null) return null
  meta.quotaSeq = list.seq
  const quotas: Record<string, AgentQuota> = {}
  for (const q of list.quotas) quotas[q.agentId] = q
  usageState.quotas = { ...usageState.quotas, [m]: quotas }
  for (const e of missed) onQuotaEvent(e)
  return list.seq
}

/** Forgets every machine's quotas and e-mails and drops the loads under way, as on signing out. */
export function resetUsage(): void {
  metas.clear()
  usageState.quotas = {}
  usageState.kinds = []
  emailGeneration++
  asking.clear()
  wasReady.clear()
  usageState.emails = {}
  usageState.lastEmails = {}
}

/** Forgets machine `m`'s e-mails asked this page (not the last ones read), to ask them again. */
function forgetEmails(m: MachineId): void {
  asking.delete(m)
  usageState.emails = { ...usageState.emails, [m]: {} }
}

/**
 * Asks for the e-mail of each agent of machine `m` in `agentIds` not asked yet this page and not
 * being asked, once each. A failure is kept as no e-mail, without the app's "Can't reach": the
 * e-mail is extra, and the panel just leaves its line out (PRD-32 decision 4). Resolves once every
 * answer is kept.
 */
export async function askEmails(m: MachineId, agentIds: readonly string[]): Promise<void> {
  const mine = emailGeneration
  const set = askingOf(m)
  const asked = usageState.emails[m] ?? {}
  const ask = [...new Set(agentIds)].filter((id) => !Object.hasOwn(asked, id) && !set.has(id))
  await Promise.all(
    ask.map(async (id) => {
      set.add(id)
      let email: string | null = null
      let read = false
      try {
        email = await getAgentAccount(id, m)
        read = true
      } catch {
        // No e-mail, below; the last one read stays.
      }
      if (mine !== emailGeneration || asking.get(m) !== set) return
      set.delete(id)
      usageState.emails = { ...usageState.emails, [m]: { ...usageState.emails[m], [id]: email } }
      if (read) {
        const last = usageState.lastEmails
        usageState.lastEmails = { ...last, [m]: { ...last[m], [id]: email } }
      }
    }),
  )
}

/**
 * Forgets the quota of every agent of machine `m` not in `ids`: one with no conversation left.
 * Should it have one again, it shows `Loading…` until the core reads it, not an old number.
 */
export function keepQuotasOf(m: MachineId, ids: readonly string[]): void {
  const keep = new Set(ids)
  const mine = usageState.quotas[m] ?? {}
  const gone = Object.keys(mine).filter((id) => !keep.has(id))
  if (gone.length === 0) return
  const quotas = { ...mine }
  for (const id of gone) delete quotas[id]
  usageState.quotas = { ...usageState.quotas, [m]: quotas }
}

/** `by` without the machines not in `keep`; `by` itself when there are none. */
function onlyOf<T>(by: ByMachine<T>, keep: ReadonlySet<MachineId>): ByMachine<T> {
  const gone = Object.keys(by).filter((m) => !keep.has(m))
  if (gone.length === 0) return by
  const rest = { ...by }
  for (const m of gone) delete rest[m]
  return rest
}

/** Forgets everything kept of the machines not in `order`: those removed. */
export function keepMachines(order: readonly MachineId[]): void {
  const keep = new Set(order)
  for (const map of [metas, asking, wasReady]) {
    for (const m of [...map.keys()]) if (!keep.has(m)) map.delete(m)
  }
  const quotas = onlyOf(usageState.quotas, keep)
  if (quotas !== usageState.quotas) usageState.quotas = quotas
  const emails = onlyOf(usageState.emails, keep)
  if (emails !== usageState.emails) usageState.emails = emails
  const lastEmails = onlyOf(usageState.lastEmails, keep)
  if (lastEmails !== usageState.lastEmails) usageState.lastEmails = lastEmails
}

/**
 * Looks at whether each other machine is connected and compatible, once `machinesState.list`
 * changed. One that turned so is read again and its e-mails are forgotten, for the panel to ask
 * them anew. With `listed`, the list was just read along with the lists, which read the quotas
 * themselves: a machine not seen before is only noted. Otherwise a machine not seen before (just
 * added) was not.
 */
export function noteMachineStates(listed: boolean): void {
  for (const x of machinesState.list) {
    const ready = machineReady(x.id)
    const before = wasReady.get(x.id)
    wasReady.set(x.id, ready)
    if (!ready || before === true || (listed && before === undefined)) continue
    if (!listed) void loadQuotas(x.id)
    forgetEmails(x.id)
  }
}

function onQuotaEvent(e: AgentEvent) {
  if (e.type !== 'agent.quota' || !machinesState.order.includes(e.machine)) return
  const m = e.machine
  const meta = metaOf(m)
  meta.whileLoading?.push(e)
  if (e.seq <= meta.quotaSeq) return
  const q = e.data as AgentQuota
  if (typeof q?.agentId !== 'string') return
  usageState.quotas = { ...usageState.quotas, [m]: { ...usageState.quotas[m], [q.agentId]: q } }
}

// Its quota needs nothing here: the core sends the new account's as `agent.quota`.
function onAccountEvent(e: AgentEvent) {
  if (e.type !== 'agent.account' || !machinesState.order.includes(e.machine)) return
  const m = e.machine
  forgetEmails(m)
  const { [String(e.data?.agentId)]: _old, ...last } = usageState.lastEmails[m] ?? {}
  usageState.lastEmails = { ...usageState.lastEmails, [m]: last }
}

onAgentEvent(onQuotaEvent)
onAgentEvent(onAccountEvent)
// What was missed of another machine cannot be given: read its quotas and e-mails again.
onMachineResync((m) => {
  if (m === 'local' || !machinesState.order.includes(m)) return
  void loadQuotas(m)
  forgetEmails(m)
})

/** An agent with a line in the usage panel. */
export interface UsageRow {
  agentId: string
  name: string
}

/**
 * The agents with a conversation on `sessions` (the list, not what the search shows), once each:
 * by the place of their kind in `kinds` (kinds not there last), then by their place in `agents`
 * (sorted by name). An agent not in `agents` takes the name its conversation gives, an unknown
 * kind, and goes after those in `agents`, by name (case aside), then id.
 */
export function usageRows(
  sessions: readonly Session[] | null,
  agents: readonly Agent[] | null,
  kinds: readonly string[],
): UsageRow[] {
  if (!sessions) return []
  const named = new Map<string, string>()
  for (const s of sessions) if (!named.has(s.agentId)) named.set(s.agentId, s.agentName)
  const known = agents ?? []
  const rows = [...named].map(([agentId, sessionName]) => {
    const at = known.findIndex((a) => a.id === agentId)
    const agent = at < 0 ? undefined : known[at]
    const kindAt = agent ? kinds.indexOf(agent.kind) : -1
    return {
      agentId,
      name: agent?.name ?? sessionName,
      kindOrder: kindAt < 0 ? kinds.length : kindAt,
      agentOrder: at < 0 ? known.length : at,
    }
  })
  rows.sort((a, b) => {
    if (a.kindOrder !== b.kindOrder) return a.kindOrder - b.kindOrder
    if (a.agentOrder !== b.agentOrder) return a.agentOrder - b.agentOrder
    const an = a.name.toLowerCase()
    const bn = b.name.toLowerCase()
    if (an !== bn) return an < bn ? -1 : 1
    return a.agentId < b.agentId ? -1 : a.agentId > b.agentId ? 1 : 0
  })
  return rows.map(({ agentId, name }) => ({ agentId, name }))
}

/** How a machine is to the usage panel: `ready` when connected and compatible (or this one). */
export type UsageMachineState = 'ready' | 'offline' | 'incompatible'

/** One machine's part of the usage panel. */
export interface UsageMachine {
  id: MachineId
  /** The name on its labels: `This computer` for this one. */
  name: string
  state: UsageMachineState
  /** Its rows, as `usageRows` gives them. */
  rows: readonly UsageRow[]
  /** The kind of each of its agents, by agent id; an agent not there is of no known kind. */
  kinds: Readonly<Record<string, string>>
}

/** An agent of a usage block. */
export interface UsageMember {
  machine: MachineId
  agentId: string
  name: string
}

/** The short word a usage block shows instead of the windows. */
export type UsageShort = 'loading' | 'not_signed_in' | 'unavailable' | 'offline' | 'incompatible'

/** One block of the usage panel: one agent, or the agents of one account on several machines. */
export interface UsageBlock {
  /** Its first member's machine and agent id. */
  key: string
  /** In the machines' order; more than one when merged. */
  members: UsageMember[]
  /** The quota shown; `null` when none is known or none is to be shown. */
  quota: AgentQuota | null
  /** The short word instead of the windows; `null` when `quota` has windows to show. */
  short: UsageShort | null
  email: string | null
  /** One for each member's machine, when more than one machine has a conversation. */
  labels: string[]
  merged: boolean
  /** Whether the conversation on the address is one of a member's. */
  current: boolean
}

/** What the usage blocks are made from: `usageState` or the like. */
export interface UsageData {
  quotas: ByMachine<Record<string, AgentQuota>>
  emails: ByMachine<Record<string, string | null>>
  lastEmails: ByMachine<Record<string, string | null>>
}

/** The short word for quota `q` of a machine that is ready; `null` when it has numbers. */
function shortOf(q: AgentQuota | null): UsageShort | null {
  if (!q || (q.quota === null && q.error === null)) return 'loading'
  if (q.quota !== null) return null
  return q.error?.kind === 'not_signed_in' ? 'not_signed_in' : 'unavailable'
}

/**
 * The usage panel's blocks: each machine's rows in the order of `machines`. The agents of one
 * kind and one account (the e-mail last read, so a machine gone away stays merged) on different
 * machines make one block, where the first of them is; one of no known kind is never merged.
 * When more than one machine has rows, each block has its members' machines' labels, saying when
 * one is offline or incompatible. A block shows the quota read last of its members on machines
 * that are ready (one never read does not count; none read, the first such member's), and the
 * e-mail; none ready, the short word of the first member's machine and no e-mail. `current` is
 * the conversation's machine and agent on the address, if any.
 */
export function usageBlocks(
  machines: readonly UsageMachine[],
  data: UsageData,
  current: { machine: MachineId; agentId: string } | null,
): UsageBlock[] {
  const byId = new Map(machines.map((x) => [x.id, x]))
  const groups: UsageMember[][] = []
  // The groups that may be merged into, by kind and e-mail.
  const mergeable = new Map<string, UsageMember[][]>()
  for (const x of machines) {
    for (const row of x.rows) {
      const member = { machine: x.id, agentId: row.agentId, name: row.name }
      const kind = x.kinds[row.agentId]
      const email = data.lastEmails[x.id]?.[row.agentId]
      if (kind === undefined || typeof email !== 'string') {
        groups.push([member])
        continue
      }
      const key = `${kind}\n${email}`
      const same = mergeable.get(key) ?? []
      const into = same.find((g) => !g.some((o) => o.machine === x.id))
      if (into) {
        into.push(member)
        continue
      }
      const group = [member]
      groups.push(group)
      mergeable.set(key, [...same, group])
    }
  }

  const labelled = machines.filter((x) => x.rows.length > 0).length > 1
  const labelOf = (x: UsageMachine) =>
    texts.usageMachineLabel(
      x.name,
      x.state === 'offline'
        ? texts.usageOffline
        : x.state === 'incompatible'
          ? texts.usageIncompatible
          : null,
    )
  return groups.map((members) => {
    const first = members[0]!
    const machineOf = (m: UsageMember) => byId.get(m.machine)!
    const quotaOf = (m: UsageMember) => data.quotas[m.machine]?.[m.agentId] ?? null
    const merged = members.length > 1
    const block = {
      key: `${first.machine}\n${first.agentId}`,
      members,
      labels: labelled ? members.map((m) => labelOf(machineOf(m))) : [],
      merged,
      current: members.some(
        (m) => m.machine === current?.machine && m.agentId === current.agentId,
      ),
    }
    const ready = members.filter((m) => machineOf(m).state === 'ready')
    if (ready.length === 0) {
      const state = machineOf(first).state as Exclude<UsageMachineState, 'ready'>
      return { ...block, quota: null, short: state, email: null }
    }
    let shown = ready[0]!
    let newest: number | null = null
    for (const m of ready) {
      const at = quotaOf(m)?.updatedAt ?? null
      if (at !== null && (newest === null || at > newest)) {
        newest = at
        shown = m
      }
    }
    const quota = quotaOf(shown)
    const email = merged
      ? (data.lastEmails[first.machine]?.[first.agentId] ?? null)
      : (data.emails[first.machine]?.[first.agentId] ?? null)
    return { ...block, quota, short: shortOf(quota), email }
  })
}

/** What one window shows at a time. */
export interface WindowView {
  id: string
  label: string
  /** Used, in basis points; 0 once the window has reset. */
  bp: number
  percent: string
  level: UsageLevel
  /** Time to the reset (`1h 52m`), or `—` when there is none or it has passed. */
  countdown: string
  /** When it resets, in the browser's time zone; `null` when there is none or it has passed. */
  time: string | null
}

/**
 * A window at `now` (milliseconds): once its reset has come (or had come when the agent said
 * so), nothing is used and there is no countdown (PRD-17 decision 12).
 */
export function windowView(w: QuotaWindow, now: number): WindowView {
  const reset = w.resetsAt === null ? null : w.resetsAt * 1000
  const passed = reset !== null && reset <= now
  const bp = passed ? 0 : w.usedBp
  return {
    id: w.id,
    label: w.label,
    bp,
    percent: texts.usagePercent(percentOfBp(bp)),
    level: levelOfBp(bp),
    countdown: reset === null || passed ? texts.usageNoReset : formatCountdown(reset - now),
    time: reset === null || passed ? null : formatClock(w.resetsAt!),
  }
}

/** Time left (milliseconds) as `<1m`, `52m`, `1h 52m` or `4d 20h`, rounded down. */
export function formatCountdown(ms: number): string {
  const s = Math.floor(ms / 1000)
  if (s < 60) return texts.usageSoon
  const m = Math.floor(s / 60)
  if (m < 60) return texts.usageMinutes(m)
  const h = Math.floor(m / 60)
  if (h < 24) return texts.usageHours(h, m % 60)
  return texts.usageDays(Math.floor(h / 24), h % 24)
}

/**
 * A moment (unix seconds) in the browser's time zone as `12/16 09:02`: month and day as they
 * are, hours and minutes on two digits, 24 hours. Not `toLocaleString`, which differs by platform
 * and language.
 */
export function formatClock(unixSec: number): string {
  const d = new Date(unixSec * 1000)
  const two = (n: number) => String(n).padStart(2, '0')
  return `${d.getMonth() + 1}/${d.getDate()} ${two(d.getHours())}:${two(d.getMinutes())}`
}

/** Why the last read failed, as the hover says it; the core's words as they are. */
export function reasonOf(error: QuotaError): string {
  switch (error.kind) {
    case 'not_signed_in':
      return error.hint ?? texts.usageNotSignedIn
    case 'stale':
      return texts.usageStale
    case 'unavailable':
      return error.message
  }
}

const PANEL_KEY = 'alweice-hub-usage-panel'

/**
 * Whether the usage panel was left open in this browser: anything but a saved `true` (nothing
 * saved, broken JSON, another shape, storage unavailable) is folded.
 */
export function readPanelExpanded(): boolean {
  let saved: unknown
  try {
    saved = JSON.parse(localStorage.getItem(PANEL_KEY) ?? 'null')
  } catch {
    // Nothing readable is saved (broken JSON, storage unavailable): folded, below.
    saved = null
  }
  if (typeof saved !== 'object' || saved === null || Array.isArray(saved)) return false
  const expanded = (saved as Record<string, unknown>).expanded
  return typeof expanded === 'boolean' ? expanded : false
}

/** Keeps whether the usage panel is open in this browser, for the next time it is drawn. */
export function savePanelExpanded(expanded: boolean): void {
  try {
    localStorage.setItem(PANEL_KEY, JSON.stringify({ expanded }))
  } catch {
    // Storage unavailable (private mode, quota): the panel stays as it is until the page closes.
  }
}
