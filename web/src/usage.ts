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

export type ByMachine<T> = Partial<Record<MachineId, T>>

export const usageState = reactive({
  quotas: {} as ByMachine<Record<string, AgentQuota>>,
  kinds: [] as string[],
  emails: {} as ByMachine<Record<string, string | null>>,
  lastEmails: {} as ByMachine<Record<string, string | null>>,
})

interface QuotaMeta {
  generation: number
  quotaSeq: number
  whileLoading: AgentEvent[] | null
}

const metas = new Map<MachineId, QuotaMeta>()
let emailGeneration = 0
const asking = new Map<MachineId, Set<string>>()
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

function forgetEmails(m: MachineId): void {
  asking.delete(m)
  usageState.emails = { ...usageState.emails, [m]: {} }
}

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

export function keepQuotasOf(m: MachineId, ids: readonly string[]): void {
  const keep = new Set(ids)
  const mine = usageState.quotas[m] ?? {}
  const gone = Object.keys(mine).filter((id) => !keep.has(id))
  if (gone.length === 0) return
  const quotas = { ...mine }
  for (const id of gone) delete quotas[id]
  usageState.quotas = { ...usageState.quotas, [m]: quotas }
}

function onlyOf<T>(by: ByMachine<T>, keep: ReadonlySet<MachineId>): ByMachine<T> {
  const gone = Object.keys(by).filter((m) => !keep.has(m))
  if (gone.length === 0) return by
  const rest = { ...by }
  for (const m of gone) delete rest[m]
  return rest
}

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

function onAccountEvent(e: AgentEvent) {
  if (e.type !== 'agent.account' || !machinesState.order.includes(e.machine)) return
  const m = e.machine
  forgetEmails(m)
  const { [String(e.data?.agentId)]: _old, ...last } = usageState.lastEmails[m] ?? {}
  usageState.lastEmails = { ...usageState.lastEmails, [m]: last }
}

onAgentEvent(onQuotaEvent)
onAgentEvent(onAccountEvent)
onMachineResync((m) => {
  if (m === 'local' || !machinesState.order.includes(m)) return
  void loadQuotas(m)
  forgetEmails(m)
})

export interface UsageRow {
  agentId: string
  name: string
}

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

export type UsageMachineState = 'ready' | 'offline' | 'incompatible'

export interface UsageMachine {
  id: MachineId
  name: string
  state: UsageMachineState
  rows: readonly UsageRow[]
  kinds: Readonly<Record<string, string>>
}

export interface UsageMember {
  machine: MachineId
  agentId: string
  name: string
}

export type UsageShort = 'loading' | 'not_signed_in' | 'unavailable' | 'offline' | 'incompatible'

export interface UsageBlock {
  key: string
  members: UsageMember[]
  quota: AgentQuota | null
  short: UsageShort | null
  email: string | null
  labels: string[]
  merged: boolean
  current: boolean
}

export interface UsageData {
  quotas: ByMachine<Record<string, AgentQuota>>
  emails: ByMachine<Record<string, string | null>>
  lastEmails: ByMachine<Record<string, string | null>>
}

function shortOf(q: AgentQuota | null): UsageShort | null {
  if (!q || (q.quota === null && q.error === null)) return 'loading'
  if (q.quota !== null) return null
  return q.error?.kind === 'not_signed_in' ? 'not_signed_in' : 'unavailable'
}

export function usageBlocks(
  machines: readonly UsageMachine[],
  data: UsageData,
  current: { machine: MachineId; agentId: string } | null,
): UsageBlock[] {
  const byId = new Map(machines.map((x) => [x.id, x]))
  const groups: UsageMember[][] = []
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

export interface WindowView {
  id: string
  label: string
  bp: number
  percent: string
  level: UsageLevel
  countdown: string
  time: string | null
}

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

export function formatCountdown(ms: number): string {
  const s = Math.floor(ms / 1000)
  if (s < 60) return texts.usageSoon
  const m = Math.floor(s / 60)
  if (m < 60) return texts.usageMinutes(m)
  const h = Math.floor(m / 60)
  if (h < 24) return texts.usageHours(h, m % 60)
  return texts.usageDays(Math.floor(h / 24), h % 24)
}

/** Not `toLocaleString`, which differs by platform and language. */
export function formatClock(unixSec: number): string {
  const d = new Date(unixSec * 1000)
  const two = (n: number) => String(n).padStart(2, '0')
  return `${d.getMonth() + 1}/${d.getDate()} ${two(d.getHours())}:${two(d.getMinutes())}`
}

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

export function readPanelExpanded(): boolean {
  let saved: unknown
  try {
    saved = JSON.parse(localStorage.getItem(PANEL_KEY) ?? 'null')
  } catch {
    saved = null
  }
  if (typeof saved !== 'object' || saved === null || Array.isArray(saved)) return false
  const expanded = (saved as Record<string, unknown>).expanded
  return typeof expanded === 'boolean' ? expanded : false
}

export function savePanelExpanded(expanded: boolean): void {
  try {
    localStorage.setItem(PANEL_KEY, JSON.stringify({ expanded }))
  } catch {
  }
}
