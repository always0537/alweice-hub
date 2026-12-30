import type { MachineId, Session, SessionFolder } from '../../api'
import { baseName, parentName } from '../../paths'
import { STATUS_ORDER, statusOf, titleOf, type GroupStatus, type SessionStatus } from '../../sessions'
import { texts } from '../../texts'

export type GroupBy = 'project' | 'status'
export type SortBy = 'added' | 'lastSent'
export interface Prefs {
  groupBy: GroupBy
  sortBy: SortBy
  collapsed: string[]
}
export interface Filter {
  query: string
}

export interface Card {
  session: Session
  status: SessionStatus
  showWhere: boolean
  where: string
}
export interface Workspace {
  key: string
  icon: 'main' | 'worktree' | 'folder'
  label: string
  tip: string
  gitUnreadable: boolean
  missing: boolean
  newIn: string
  cards: Card[]
  collapsed: boolean
  count: number
  worst: SessionStatus
}
export interface Project {
  key: string
  name: string
  hint: string | null
  single: Workspace | null
  title: string
  workspaces: Workspace[]
  collapsed: boolean
  count: number
  worst: SessionStatus
}
export interface StatusGroup {
  key: string
  status: GroupStatus
  cards: Card[]
  collapsed: boolean
  count: number
}
export interface Pinned {
  key: string
  cards: Card[]
  collapsed: boolean
  count: number
  worst: SessionStatus
}
export interface Tree {
  pinned: Pinned | null
  groups: Project[] | StatusGroup[]
  order: string[]
  keysOf: Record<string, string[]>
}

const PINNED_KEY = 'pinned'
const NO_FILTER: Filter = { query: '' }
const CROCKFORD = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'

function idTime(id: string): number {
  if (id.length !== 26) return 0
  let ms = 0
  for (const c of id.slice(0, 10).toUpperCase()) {
    const digit = CROCKFORD.indexOf(c)
    if (digit < 0) return 0
    ms = ms * 32 + digit
  }
  return ms
}

function inGit(f: SessionFolder): boolean {
  return f.kind === 'main' || f.kind === 'worktree'
}

function branchText(f: SessionFolder): string {
  return f.branch ?? texts.detachedAt(f.head ?? '')
}

function projectKey(s: Session): string {
  return `pj:${s.folder.repo?.key ?? s.folder.key}`
}

function projectName(s: Session): string {
  return s.folder.repo?.name ?? baseName(s.cwd)
}

function whereOf(s: Session): string {
  const f = s.folder
  if (!inGit(f)) return baseName(s.cwd)
  const path = f.subpath !== null ? `${projectName(s)}/${f.subpath}` : projectName(s)
  return `${path} · ${branchText(f)}`
}

function comparer(sortBy: SortBy): (a: Session, b: Session) => number {
  const byId = (a: Session, b: Session) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0)
  if (sortBy === 'added') return byId
  const key = (s: Session) => (s.lastSentAt !== null ? s.lastSentAt * 1000 : idTime(s.id))
  return (a, b) => key(b) - key(a) || byId(a, b)
}

function byPin(a: Card, b: Card): number {
  const id = a.session.id < b.session.id ? 1 : a.session.id > b.session.id ? -1 : 0
  return (b.session.pinnedAt ?? 0) - (a.session.pinnedAt ?? 0) || id
}

const MOST_URGENT_FIRST: readonly SessionStatus[] = [
  'waiting',
  'failed',
  'done',
  'working',
  'waitingLead',
  'background',
  'idle',
  'ended',
]

function worstOf(cards: Card[]): SessionStatus {
  let worst = MOST_URGENT_FIRST.length - 1
  for (const c of cards) worst = Math.min(worst, MOST_URGENT_FIRST.indexOf(c.status))
  return MOST_URGENT_FIRST[worst]!
}

function groupOf(card: Card): GroupStatus {
  return card.status === 'waitingLead' ? 'working' : card.status
}

function matches(card: Card, filter: Filter): boolean {
  const q = filter.query.trim().toLowerCase()
  if (!q) return true
  const s = card.session
  return [titleOf(s), s.cwd, s.agentName, s.folder.branch ?? ''].some((x) =>
    x.toLowerCase().includes(q),
  )
}

function groupBy<T>(items: T[], keyOf: (item: T) => string): T[][] {
  const groups = new Map<string, T[]>()
  for (const item of items) {
    const key = keyOf(item)
    const group = groups.get(key)
    if (group) group.push(item)
    else groups.set(key, [item])
  }
  return [...groups.values()]
}

interface Context {
  cards: Card[]
  prefs: Prefs
  collapsed: Set<string>
  hints: Map<string, string | null>
  prefix: string
}

function workspaceOf(cards: Card[], ctx: Context): Workspace {
  const s = cards[0]!.session
  const f = s.folder
  const key = `${ctx.prefix}ws:${f.key}`
  let tip = s.cwd
  if (f.gitError !== null) tip = texts.cantReadGitWhy(f.gitError)
  else if (inGit(f) && f.branch === null) tip = `${s.cwd}\n${texts.notOnAnyBranch}`
  return {
    key,
    icon: f.kind === 'main' ? 'main' : f.kind === 'worktree' ? 'worktree' : 'folder',
    label: inGit(f)
      ? f.subpath !== null
        ? `${f.subpath} · ${branchText(f)}`
        : branchText(f)
      : baseName(s.cwd),
    tip,
    gitUnreadable: f.gitError !== null,
    missing: f.missing,
    newIn: s.cwd,
    cards,
    collapsed: ctx.collapsed.has(key),
    count: cards.length,
    worst: worstOf(cards),
  }
}

function projectsOf(cards: Card[], ctx: Context): Project[] {
  return groupBy(cards, (c) => projectKey(c.session)).map((mine) => {
    const s = mine[0]!.session
    const key = ctx.prefix + projectKey(s)
    const name = projectName(s)
    const workspaces = groupBy(mine, (c) => c.session.folder.key).map((w) => workspaceOf(w, ctx))
    const single = workspaces.length === 1 ? workspaces[0]! : null
    let title = name
    if (single !== null && single.icon !== 'folder') {
      title = s.folder.subpath !== null ? `${name}/${single.label}` : `${name} · ${single.label}`
    }
    return {
      key,
      name,
      hint: ctx.hints.get(key) ?? null,
      single,
      title,
      workspaces: single !== null ? [] : workspaces,
      collapsed: ctx.collapsed.has(key),
      count: mine.length,
      worst: worstOf(mine),
    }
  })
}

function statusGroupsOf(cards: Card[], ctx: Context): StatusGroup[] {
  return STATUS_ORDER.flatMap((status) => {
    const mine = cards
      .filter((c) => groupOf(c) === status)
      .map((c) => ({ ...c, showWhere: true }))
    if (mine.length === 0) return []
    const key = `${ctx.prefix}st:${status}`
    return [{ key, status, cards: mine, collapsed: ctx.collapsed.has(key), count: mine.length }]
  })
}

function layout(ctx: Context, filter: Filter): Pick<Tree, 'pinned' | 'groups'> {
  const shown = ctx.cards.filter((c) => matches(c, filter))
  const pinnedCards = shown
    .filter((c) => c.session.pinnedAt !== null)
    .map((c) => ({ ...c, showWhere: true }))
    .sort(byPin)
  const rest = shown.filter((c) => c.session.pinnedAt === null)
  const pinned: Pinned | null =
    pinnedCards.length === 0
      ? null
      : {
          key: ctx.prefix + PINNED_KEY,
          cards: pinnedCards,
          collapsed: ctx.collapsed.has(ctx.prefix + PINNED_KEY),
          count: pinnedCards.length,
          worst: worstOf(pinnedCards),
        }
  const groups = ctx.prefs.groupBy === 'status' ? statusGroupsOf(rest, ctx) : projectsOf(rest, ctx)
  return { pinned, groups }
}

function walk(tree: Pick<Tree, 'pinned' | 'groups'>): [Card, string[]][] {
  const { pinned } = tree
  const out: [Card, string[]][] = pinned ? pinned.cards.map((c) => [c, [pinned.key]]) : []
  for (const g of tree.groups) {
    if ('status' in g) {
      for (const c of g.cards) out.push([c, [g.key]])
    } else if (g.single !== null) {
      for (const c of g.single.cards) out.push([c, [g.key]])
    } else {
      for (const w of g.workspaces) for (const c of w.cards) out.push([c, [g.key, w.key]])
    }
  }
  return out
}

function hintsOf(sessions: Session[]): Map<string, string | null> {
  const byName = new Map<string, Map<string, string | null>>()
  for (const s of sessions) {
    const name = projectName(s)
    const keys = byName.get(name) ?? new Map<string, string | null>()
    keys.set(projectKey(s), parentName(s.folder.repo?.root ?? s.cwd))
    byName.set(name, keys)
  }
  const hints = new Map<string, string | null>()
  for (const keys of byName.values()) {
    if (keys.size > 1) for (const [key, hint] of keys) hints.set(key, hint)
  }
  return hints
}

/** This machine's keys have no prefix: those saved before there were other machines have none. */
export function keyPrefix(m: MachineId): string {
  return m === 'local' ? '' : `m:${m}:`
}

export function buildTree(
  sessions: Session[],
  shown: ReadonlySet<string> | null,
  prefs: Prefs,
  filter: Filter,
  prefix = '',
): Tree {
  const compare = comparer(prefs.sortBy)
  const cards = sessions
    .map((s) => ({
      session: s,
      status: statusOf(s, shown?.has(s.id) ?? false),
      showWhere: false,
      where: whereOf(s),
    }))
    .sort((a, b) => compare(a.session, b.session))
  const ctx: Context = {
    cards,
    prefs,
    collapsed: new Set(prefs.collapsed),
    hints: hintsOf(sessions),
    prefix,
  }

  const whole = walk(layout(ctx, NO_FILTER))
  const keysOf: Record<string, string[]> = {}
  for (const [c, keys] of whole) keysOf[c.session.id] = keys

  return {
    ...layout(ctx, filter),
    order: whole.map(([c]) => c.session.id),
    keysOf,
  }
}

export interface MachineTree {
  machine: MachineId
  tree: Tree
  collapsed: boolean
  count: number
  worst: SessionStatus | null
}

export function buildMachines(
  order: readonly MachineId[],
  listOf: (m: MachineId) => Session[] | null,
  shown: readonly { machine: MachineId; id: string }[] | null,
  prefs: Prefs,
  filter: Filter,
  collapsedMachines: readonly MachineId[],
): MachineTree[] {
  return order.map((machine) => {
    const here = new Set(shown?.filter((s) => s.machine === machine).map((s) => s.id))
    const tree = buildTree(listOf(machine) ?? [], here, prefs, filter, keyPrefix(machine))
    const cards = walk(tree).map(([c]) => c)
    return {
      machine,
      tree,
      collapsed: collapsedMachines.includes(machine),
      count: cards.length,
      worst: cards.length > 0 ? worstOf(cards) : null,
    }
  })
}

export function keysStillThere(
  collapsed: readonly string[],
  lists: readonly { machine: MachineId; sessions: Session[] | null }[],
  machinesKnown: boolean,
): Set<string> {
  const present = new Set<string>()
  const unknown = new Set<string>()
  const prefixes = new Set<string>()
  for (const { machine, sessions } of lists) {
    const prefix = keyPrefix(machine)
    prefixes.add(prefix)
    if (sessions === null) {
      unknown.add(prefix)
      continue
    }
    present.add(prefix + PINNED_KEY)
    for (const s of STATUS_ORDER) present.add(`${prefix}st:${s}`)
    const byProject: Prefs = { groupBy: 'project', sortBy: 'added', collapsed: [] }
    const tree = buildTree(sessions, null, byProject, NO_FILTER, prefix)
    for (const keys of Object.values(tree.keysOf)) for (const k of keys) present.add(k)
  }
  for (const k of collapsed) {
    const prefix = machinePrefixOf(k)
    if (unknown.has(prefix) || (!machinesKnown && !prefixes.has(prefix))) present.add(k)
  }
  return present
}

function machinePrefixOf(key: string): string {
  if (!key.startsWith('m:')) return ''
  const end = key.indexOf(':', 2)
  return end < 0 ? '' : key.slice(0, end + 1)
}
