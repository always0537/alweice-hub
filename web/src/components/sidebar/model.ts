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
  machine: MachineId
  session: Session
  status: SessionStatus
  light: SessionStatus
  group: GroupStatus
  showWhere: boolean
  where: string
  team: Team | null
}
export interface Team {
  key: string
  workers: Card[]
  foldable: boolean
  collapsed: boolean
  count: number
  working: number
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

function withWorkers(card: Card): Card[] {
  return card.team === null ? [card] : [card, ...card.team.workers]
}

function groupOf(status: SessionStatus): GroupStatus {
  return status === 'waitingLead' ? 'working' : status
}

function groupOfTeam(lead: Card, workers: Card[]): GroupStatus {
  const all = [lead, ...workers]
  if (all.some((c) => c.status === 'waiting')) return 'waiting'
  if (lead.status === 'failed') return 'failed'
  if (all.some((c) => c.session.turnRunning || c.status === 'waitingLead')) return 'working'
  return lead.group
}

function hasWork(s: Session): boolean {
  return s.state === 'running' && (s.turnRunning || (s.background ?? []).length > 0)
}

function cardOf(machine: MachineId, session: Session, shown: boolean): Card {
  const status = statusOf(session, shown)
  return {
    machine,
    session,
    status,
    light: status,
    group: groupOf(status),
    showWhere: false,
    where: whereOf(session),
    team: null,
  }
}

function teamKey(prefix: string, lead: string): string {
  return `${prefix}tm:${lead}`
}

function withTeam(lead: Card, workers: Card[], ctx: Pick<Context, 'collapsed' | 'prefix'>): Card {
  const key = teamKey(ctx.prefix, lead.session.id)
  const elsewhere = (w: Card) =>
    w.machine !== lead.machine || w.session.folder.key !== lead.session.folder.key
  const all = [lead, ...workers]
  const collapsed = ctx.collapsed.has(key)
  return {
    ...lead,
    light: collapsed ? worstOf(all) : lead.status,
    group: groupOfTeam(lead, workers),
    team: {
      key,
      workers: workers.map((w) => ({ ...w, showWhere: elsewhere(w) })),
      foldable: true,
      collapsed,
      count: all.length,
      working: all.filter((c) => hasWork(c.session)).length,
    },
  }
}

function matches(card: Card, q: string): boolean {
  const s = card.session
  return [titleOf(s), s.cwd, s.agentName, s.folder.branch ?? ''].some((x) =>
    x.toLowerCase().includes(q),
  )
}

function found(cards: Card[], filter: Filter): Card[] {
  const q = filter.query.trim().toLowerCase()
  if (!q) return cards
  return cards.flatMap((card) => {
    if (card.team === null) return matches(card, q) ? [card] : []
    const workers = card.team.workers.filter((w) => matches(w, q))
    if (workers.length === 0 && !matches(card, q)) return []
    const team = { ...card.team, workers, foldable: false, collapsed: false }
    return [{ ...card, light: card.status, team }]
  })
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

function countAndWorst(cards: Card[]): { count: number; worst: SessionStatus } {
  const all = cards.flatMap(withWorkers)
  return { count: all.length, worst: worstOf(all) }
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
    ...countAndWorst(cards),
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
      ...countAndWorst(mine),
    }
  })
}

function statusGroupsOf(cards: Card[], ctx: Context): StatusGroup[] {
  return STATUS_ORDER.flatMap((status) => {
    const mine = cards
      .filter((c) => c.group === status)
      .map((c) => ({ ...c, showWhere: true }))
    if (mine.length === 0) return []
    const key = `${ctx.prefix}st:${status}`
    const { count } = countAndWorst(mine)
    return [{ key, status, cards: mine, collapsed: ctx.collapsed.has(key), count }]
  })
}

function layout(ctx: Context, filter: Filter): Pick<Tree, 'pinned' | 'groups'> {
  const shown = found(ctx.cards, filter)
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
          ...countAndWorst(pinnedCards),
        }
  const groups = ctx.prefs.groupBy === 'status' ? statusGroupsOf(rest, ctx) : projectsOf(rest, ctx)
  return { pinned, groups }
}

function walkTeams(cards: Card[], keys: string[]): [Card, string[]][] {
  return cards.flatMap((c) => {
    const { team } = c
    const workers = team?.workers.map((w): [Card, string[]] => [w, [...keys, team.key]]) ?? []
    return [[c, keys], ...workers]
  })
}

function walk(tree: Pick<Tree, 'pinned' | 'groups'>): [Card, string[]][] {
  const { pinned } = tree
  const out = pinned ? walkTeams(pinned.cards, [pinned.key]) : []
  for (const g of tree.groups) {
    if ('status' in g) {
      out.push(...walkTeams(g.cards, [g.key]))
    } else if (g.single !== null) {
      out.push(...walkTeams(g.single.cards, [g.key]))
    } else {
      for (const w of g.workspaces) out.push(...walkTeams(w.cards, [g.key, w.key]))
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

function keyIn(tree: MachineId, m: MachineId, id: string): string {
  return tree === m ? id : `${m}/${id}`
}

export function buildTree(
  sessions: Session[],
  shown: ReadonlySet<string> | null,
  prefs: Prefs,
  filter: Filter,
  machine: MachineId = 'local',
  workersOf: ReadonlyMap<string, Card[]> = new Map(),
): Tree {
  const compare = comparer(prefs.sortBy)
  const inOrder = (cards: Card[]) => [...cards].sort((a, b) => compare(a.session, b.session))
  const prefix = keyPrefix(machine)
  const collapsed = new Set(prefs.collapsed)
  const cards = sessions.map((s) => {
    const card = cardOf(machine, s, shown?.has(s.id) ?? false)
    const workers = workersOf.get(s.id)
    return workers ? withTeam(card, inOrder(workers), { collapsed, prefix }) : card
  })
  const ctx: Context = {
    cards: inOrder(cards),
    prefs,
    collapsed,
    hints: hintsOf(sessions),
    prefix,
  }

  const whole = walk(layout(ctx, NO_FILTER))
  const keysOf: Record<string, string[]> = {}
  for (const [c, keys] of whole) keysOf[keyIn(machine, c.machine, c.session.id)] = keys

  return {
    ...layout(ctx, filter),
    order: whole.map(([c]) => c.session.id),
    keysOf,
  }
}

interface MachineList {
  machine: MachineId
  sessions: Session[]
}
interface Roster extends MachineList {
  workersOf: Map<string, Card[]>
}

function rostersOf(
  lists: readonly MachineList[],
  isShown: (m: MachineId, id: string) => boolean,
): Roster[] {
  const rosters = lists.map(
    ({ machine }): Roster => ({ machine, sessions: [], workersOf: new Map() }),
  )
  const rosterOfLead = new Map<string, Roster>()
  lists.forEach(({ sessions }, i) => {
    for (const s of sessions) {
      if (!s.lead && !rosterOfLead.has(s.id)) rosterOfLead.set(s.id, rosters[i]!)
    }
  })
  lists.forEach(({ machine, sessions }, i) => {
    for (const s of sessions) {
      const roster = s.lead ? rosterOfLead.get(s.lead.session) : undefined
      if (!s.lead || !roster) {
        rosters[i]!.sessions.push(s)
        continue
      }
      const worker = cardOf(machine, s, isShown(machine, s.id))
      const others = roster.workersOf.get(s.lead.session)
      if (others) others.push(worker)
      else roster.workersOf.set(s.lead.session, [worker])
    }
  })
  return rosters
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
  const lists = order.map((machine) => ({ machine, sessions: listOf(machine) ?? [] }))
  const isShown = (m: MachineId, id: string) =>
    shown?.some((s) => s.machine === m && s.id === id) ?? false
  return rostersOf(lists, isShown).map(({ machine, sessions, workersOf }) => {
    const here = new Set(shown?.filter((s) => s.machine === machine).map((s) => s.id))
    const tree = buildTree(sessions, here, prefs, filter, machine, workersOf)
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

export interface Place {
  machine: MachineId
  groups: string[]
  team: string | null
}

export function placeOf(
  machines: readonly MachineTree[],
  at: { machine: MachineId; id: string },
): Place | null {
  for (const { machine, tree } of machines) {
    const keys = tree.keysOf[keyIn(machine, at.machine, at.id)]
    if (!keys) continue
    const isTeam = (key: string) => key.startsWith(teamKey(keyPrefix(machine), ''))
    return {
      machine,
      groups: keys.filter((k) => !isTeam(k)),
      team: keys.find(isTeam) ?? null,
    }
  }
  return null
}

export function keysStillThere(
  collapsed: readonly string[],
  lists: readonly { machine: MachineId; sessions: Session[] | null }[],
  machinesKnown: boolean,
): Set<string> {
  const present = new Set<string>()
  const unknown = new Set<string>()
  const prefixes = new Set<string>()
  const read: MachineList[] = []
  for (const { machine, sessions } of lists) {
    const prefix = keyPrefix(machine)
    prefixes.add(prefix)
    if (sessions === null) unknown.add(prefix)
    else read.push({ machine, sessions })
  }
  const workersMayCome = unknown.size > 0 || !machinesKnown
  for (const { machine, sessions, workersOf } of rostersOf(read, () => false)) {
    const prefix = keyPrefix(machine)
    present.add(prefix + PINNED_KEY)
    for (const s of STATUS_ORDER) present.add(`${prefix}st:${s}`)
    const byProject: Prefs = { groupBy: 'project', sortBy: 'added', collapsed: [] }
    const tree = buildTree(sessions, null, byProject, NO_FILTER, machine, workersOf)
    for (const keys of Object.values(tree.keysOf)) for (const k of keys) present.add(k)
    if (workersMayCome) for (const s of sessions) present.add(teamKey(prefix, s.id))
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
