// The agents' quota (PRD-17): the core's snapshot (`GET /api/quotas`) and its `agent.quota`
// events, the order of the agents and the kinds, and the pure functions that turn a window into
// what the usage panel shows. Loaded with the session list (sessions.ts calls `loadQuotas` and
// `resetUsage`); this file does not import sessions.ts.
//
// The snapshot carries the `seq` it includes, as the session list does: an event no newer than
// it is already in it and is dropped. Events that come while a snapshot loads are applied at once
// and kept; once the snapshot arrives it replaces everything, and those newer than it are applied
// again, so none is lost.
//
// Each agent's account e-mail, asked once a page for the rows the panel draws; signing out forgets
// them.
//
// And whether the usage panel is open, kept in this browser's localStorage.

import { reactive } from 'vue'
import {
  getAgentAccount,
  getQuotas,
  listKinds,
  type Agent,
  type AgentQuota,
  type QuotaError,
  type QuotaWindow,
  type Session,
} from './api'
import { onAgentEvent, type AgentEvent } from './events'
import { levelOfBp, percentOfBp, type UsageLevel } from './format'
import { texts } from './texts'

export const usageState = reactive({
  /** The last quota known of each agent, by agent id. */
  quotas: {} as Record<string, AgentQuota>,
  /** The kinds of agent in the core's order (`GET /api/agent-kinds`). */
  kinds: [] as string[],
  /**
   * Each agent's account e-mail, by agent id: no key, not asked yet this page; `null`, asked and
   * there is none (or asking failed).
   */
  emails: {} as Record<string, string | null>,
})

// Bumped on every load and on sign-out, so an answer that arrives late is dropped.
let generation = 0
// The `seq` of the last event the snapshot includes.
let quotaSeq = 0
// The quota events received while a snapshot loads.
let whileLoading: AgentEvent[] | null = null
// The e-mails' own counterpart of `generation`, bumped only on sign-out: `loadQuotas` bumps
// `generation` on every resync, which would drop an e-mail answered meanwhile.
let emailGeneration = 0
// The agent ids whose e-mail is being asked.
const asking = new Set<string>()

/**
 * Loads the snapshot of every agent's quota and the order of the kinds. Resolves to the
 * snapshot's `seq` once it is applied; to `null` when it failed (shown by the API layer) or a
 * newer load or a sign-out took its place. Each part keeps what it had when its read fails.
 */
export async function loadQuotas(): Promise<number | null> {
  const mine = ++generation
  whileLoading = []
  const [list] = await Promise.all([
    getQuotas().catch(() => null),
    listKinds().then(
      (kinds) => {
        if (mine === generation) usageState.kinds = kinds.map((k) => k.kind)
      },
      () => {},
    ),
  ])
  if (mine !== generation) return null
  const missed = whileLoading ?? []
  whileLoading = null
  if (list === null) return null
  quotaSeq = list.seq
  const quotas: Record<string, AgentQuota> = {}
  for (const q of list.quotas) quotas[q.agentId] = q
  usageState.quotas = quotas
  for (const e of missed) onQuotaEvent(e)
  return list.seq
}

/** Forgets every quota and drops a load under way, as on signing out. */
export function resetUsage(): void {
  generation++
  quotaSeq = 0
  whileLoading = null
  usageState.quotas = {}
  usageState.kinds = []
  emailGeneration++
  asking.clear()
  usageState.emails = {}
}

/**
 * Asks for the e-mail of each agent in `agentIds` not asked yet this page and not being asked,
 * once each. A failure is kept as no e-mail, without the app's "Can't reach": the e-mail is extra,
 * and the panel just leaves its line out (PRD-32 decision 4). Resolves once every answer is kept.
 */
export async function askEmails(agentIds: readonly string[]): Promise<void> {
  const mine = emailGeneration
  const ask = [...new Set(agentIds)].filter(
    (id) => !Object.hasOwn(usageState.emails, id) && !asking.has(id),
  )
  await Promise.all(
    ask.map(async (id) => {
      asking.add(id)
      const email = await getAgentAccount(id).catch(() => null)
      if (mine !== emailGeneration) return
      asking.delete(id)
      usageState.emails = { ...usageState.emails, [id]: email }
    }),
  )
}

/**
 * Forgets the quota of every agent not in `ids`: one with no conversation left. Should it have
 * one again, it shows `Loading…` until the core reads it, not an old number.
 */
export function keepQuotasOf(ids: readonly string[]): void {
  const keep = new Set(ids)
  const gone = Object.keys(usageState.quotas).filter((id) => !keep.has(id))
  if (gone.length === 0) return
  const quotas = { ...usageState.quotas }
  for (const id of gone) delete quotas[id]
  usageState.quotas = quotas
}

function onQuotaEvent(e: AgentEvent) {
  // Another machine's usage is PRD-34's.
  if (e.type !== 'agent.quota' || e.machine !== 'local') return
  whileLoading?.push(e)
  if (e.seq <= quotaSeq) return
  const q = e.data as AgentQuota
  if (typeof q?.agentId !== 'string') return
  usageState.quotas = { ...usageState.quotas, [q.agentId]: q }
}

onAgentEvent(onQuotaEvent)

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

/**
 * The rows the usage panel draws: all of them when expanded; folded, only the selected
 * conversation's agent, none when there is no such agent on `rows`.
 */
export function panelAgents(
  rows: readonly UsageRow[],
  selectedAgentId: string | null,
  expanded: boolean,
): UsageRow[] {
  if (expanded) return [...rows]
  return rows.filter((r) => r.agentId === selectedAgentId)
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
