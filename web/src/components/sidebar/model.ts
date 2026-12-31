import type { MachineId, Session, SessionFolder, Terminal } from '../../api'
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
export type TerminalStatus = 'working' | 'idle' | 'ended'
export interface TerminalCard {
  machine: MachineId
  terminal: Terminal
  status: TerminalStatus
  showWhere: boolean
  where: string
}
export interface StillRunning {
  machine: MachineId
  id: string
  name: string
  programs: string[]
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
  terminals: TerminalCard[]
  collapsed: boolean
  count: number
  worst: SessionStatus | null
}
export interface Project {
  key: string
  name: string
  hint: string | null
  single: Workspace | null
  title: string
  tip: string
  workspaces: Workspace[]
  collapsed: boolean
  count: number
  worst: SessionStatus | null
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
  terminals: TerminalCard[]
  collapsed: boolean
  count: number
  worst: SessionStatus | null
}
export interface TerminalGroup {
  key: string
  terminals: TerminalCard[]
  collapsed: boolean
  count: number
}
interface Groups {
  pinned: Pinned | null
  groups: Project[] | StatusGroup[]
  terminalGroup: TerminalGroup | null
}
export interface Tree extends Groups {
  order: string[]
  keysOf: Record<string, string[]>
  keysOfTerminals: Record<string, string[]>
}

type Listed = Session | Terminal
interface Section {
  cards: Card[]
  terminals: TerminalCard[]
}

const PINNED_KEY = 'pinned'
const TERMINALS_KEY = 'terminals'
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

function projectKey(s: Listed): string {
  return `pj:${s.folder.repo?.key ?? s.folder.key}`
}

function projectName(s: Listed): string {
  return s.folder.repo?.name ?? baseName(s.cwd)
}

function whereOf(s: Listed): string {
  const f = s.folder
  if (!inGit(f)) return baseName(s.cwd)
  const path = f.subpath !== null ? `${projectName(s)}/${f.subpath}` : projectName(s)
  return `${path} · ${branchText(f)}`
}

const newestFirst = (a: Listed, b: Listed) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0)

type Compare = (a: Listed, b: Listed) => number

function comparer(sortBy: SortBy): Compare {
  if (sortBy === 'added') return newestFirst
  const usedAt = (x: Listed) => ('shell' in x ? x.lastTypedAt : x.lastSentAt)
  const key = (x: Listed) => {
    const used = usedAt(x)
    return used !== null ? used * 1000 : idTime(x.id)
  }
  return (a, b) => key(b) - key(a) || newestFirst(a, b)
}

function byPin(a: Listed, b: Listed): number {
  return (b.pinnedAt ?? 0) - (a.pinnedAt ?? 0) || newestFirst(a, b)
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

function worstOf(cards: Card[]): SessionStatus | null {
  if (cards.length === 0) return null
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

function terminalStatusOf(t: Terminal): TerminalStatus {
  if (t.state === 'ended') return 'ended'
  return t.busy ? 'working' : 'idle'
}

function terminalCardOf(machine: MachineId, terminal: Terminal): TerminalCard {
  return {
    machine,
    terminal,
    status: terminalStatusOf(terminal),
    showWhere: false,
    where: whereOf(terminal),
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
    light: (collapsed ? worstOf(all) : null) ?? lead.status,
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

const anyHas = (q: string, words: string[]) => words.some((x) => x.toLowerCase().includes(q))

function matches(card: Card, q: string): boolean {
  const s = card.session
  return anyHas(q, [titleOf(s), s.cwd, s.agentName, s.folder.branch ?? ''])
}

function foundTerminals(cards: TerminalCard[], filter: Filter): TerminalCard[] {
  const q = filter.query.trim().toLowerCase()
  return cards.filter(({ terminal: t }) => anyHas(q, [t.name, t.cwd, t.folder.branch ?? '']))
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

const headOf = ({ cards, terminals }: Section): Listed => cards[0]?.session ?? terminals[0]!.terminal

function sectionsBy(
  { cards, terminals }: Section,
  keyOf: (x: Listed) => string,
  compare: Compare,
): Section[] {
  const sections = new Map<string, Section>()
  const sectionOf = (x: Listed) => {
    const key = keyOf(x)
    const section = sections.get(key) ?? { cards: [], terminals: [] }
    sections.set(key, section)
    return section
  }
  for (const c of cards) sectionOf(c.session).cards.push(c)
  for (const t of terminals) sectionOf(t.terminal).terminals.push(t)
  return [...sections.values()].sort((a, b) => compare(headOf(a), headOf(b)))
}

interface Context extends Section {
  prefs: Prefs
  compare: Compare
  collapsed: Set<string>
  hints: Map<string, string | null>
  prefix: string
}

function countAndWorst({ cards, terminals }: Section): {
  count: number
  worst: SessionStatus | null
} {
  const all = cards.flatMap(withWorkers)
  return { count: all.length + terminals.length, worst: worstOf(all) }
}

function workspaceOf(section: Section, ctx: Context): Workspace {
  const s = headOf(section)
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
    ...section,
    collapsed: ctx.collapsed.has(key),
    ...countAndWorst(section),
  }
}

function projectsOf(section: Section, ctx: Context): Project[] {
  return sectionsBy(section, projectKey, ctx.compare).map((mine) => {
    const s = headOf(mine)
    const key = ctx.prefix + projectKey(s)
    const name = projectName(s)
    const folders = sectionsBy(mine, (x) => x.folder.key, ctx.compare)
    const workspaces = folders.map((w) => workspaceOf(w, ctx))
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
      tip: single !== null ? single.tip : (s.folder.repo?.root ?? s.cwd),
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
    const { count } = countAndWorst({ cards: mine, terminals: [] })
    return [{ key, status, cards: mine, collapsed: ctx.collapsed.has(key), count }]
  })
}

function terminalGroupOf(terminals: TerminalCard[], ctx: Context): TerminalGroup | null {
  if (terminals.length === 0) return null
  const key = ctx.prefix + TERMINALS_KEY
  return {
    key,
    terminals: terminals.map((t) => ({ ...t, showWhere: true })),
    collapsed: ctx.collapsed.has(key),
    count: terminals.length,
  }
}

function pinnedOf(section: Section, ctx: Context): Pinned | null {
  if (section.cards.length + section.terminals.length === 0) return null
  const key = ctx.prefix + PINNED_KEY
  return {
    key,
    cards: section.cards
      .map((c) => ({ ...c, showWhere: true }))
      .sort((a, b) => byPin(a.session, b.session)),
    terminals: section.terminals
      .map((t) => ({ ...t, showWhere: true }))
      .sort((a, b) => byPin(a.terminal, b.terminal)),
    collapsed: ctx.collapsed.has(key),
    ...countAndWorst(section),
  }
}

function layout(ctx: Context, filter: Filter): Groups {
  const cards = found(ctx.cards, filter)
  const terminals = foundTerminals(ctx.terminals, filter)
  const isPinned = (x: Listed) => x.pinnedAt !== null
  const pinned = pinnedOf(
    {
      cards: cards.filter((c) => isPinned(c.session)),
      terminals: terminals.filter((t) => isPinned(t.terminal)),
    },
    ctx,
  )
  const rest = {
    cards: cards.filter((c) => !isPinned(c.session)),
    terminals: terminals.filter((t) => !isPinned(t.terminal)),
  }
  if (ctx.prefs.groupBy === 'project') {
    return { pinned, groups: projectsOf(rest, ctx), terminalGroup: null }
  }
  const terminalGroup = terminalGroupOf(rest.terminals, ctx)
  return { pinned, groups: statusGroupsOf(rest.cards, ctx), terminalGroup }
}

function walkTeams(cards: Card[], keys: string[]): [Card, string[]][] {
  return cards.flatMap((c) => {
    const { team } = c
    const workers = team?.workers.map((w): [Card, string[]] => [w, [...keys, team.key]]) ?? []
    return [[c, keys], ...workers]
  })
}

interface Shown extends Section {
  keys: string[]
}

function sectionsIn({ pinned, groups, terminalGroup }: Groups): Shown[] {
  const out: Shown[] = pinned ? [{ ...pinned, keys: [pinned.key] }] : []
  for (const g of groups) {
    if ('status' in g) out.push({ cards: g.cards, terminals: [], keys: [g.key] })
    else if (g.single !== null) out.push({ ...g.single, keys: [g.key] })
    else for (const w of g.workspaces) out.push({ ...w, keys: [g.key, w.key] })
  }
  if (terminalGroup) out.push({ ...terminalGroup, cards: [], keys: [terminalGroup.key] })
  return out
}

const walk = (groups: Groups): [Card, string[]][] =>
  sectionsIn(groups).flatMap(({ cards, keys }) => walkTeams(cards, keys))

const walkTerminals = (groups: Groups): [TerminalCard, string[]][] =>
  sectionsIn(groups).flatMap(({ terminals, keys }) =>
    terminals.map((t): [TerminalCard, string[]] => [t, keys]),
  )

function hintsOf(all: Listed[]): Map<string, string | null> {
  const byName = new Map<string, Map<string, string | null>>()
  for (const s of all) {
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
  terminals: readonly Terminal[] = [],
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
    terminals: [...terminals].sort(compare).map((t) => terminalCardOf(machine, t)),
    prefs,
    compare,
    collapsed,
    hints: hintsOf([...sessions, ...terminals]),
    prefix,
  }

  const all = layout(ctx, NO_FILTER)
  const whole = walk(all)
  const keysOf: Record<string, string[]> = {}
  for (const [c, keys] of whole) keysOf[keyIn(machine, c.machine, c.session.id)] = keys

  return {
    ...layout(ctx, filter),
    order: whole.map(([c]) => c.session.id),
    keysOf,
    keysOfTerminals: Object.fromEntries(
      walkTerminals(all).map(([{ terminal }, keys]) => [terminal.id, keys]),
    ),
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
  terminalsIn: (m: MachineId) => Terminal[] | null = () => null,
): MachineTree[] {
  const lists = order.map((machine) => ({ machine, sessions: listOf(machine) ?? [] }))
  const isShown = (m: MachineId, id: string) =>
    shown?.some((s) => s.machine === m && s.id === id) ?? false
  return rostersOf(lists, isShown).map(({ machine, sessions, workersOf }) => {
    const here = new Set(shown?.filter((s) => s.machine === machine).map((s) => s.id))
    const terminals = terminalsIn(machine) ?? []
    const tree = buildTree(sessions, here, prefs, filter, machine, workersOf, terminals)
    const cards = walk(tree).map(([c]) => c)
    return {
      machine,
      tree,
      collapsed: collapsedMachines.includes(machine),
      count: cards.length + walkTerminals(tree).length,
      worst: worstOf(cards),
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
  at: { kind: 'session' | 'terminal'; machine: MachineId; id: string },
): Place | null {
  for (const { machine, tree } of machines) {
    const id = keyIn(machine, at.machine, at.id)
    const keys = (at.kind === 'session' ? tree.keysOf : tree.keysOfTerminals)[id]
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
  lists: readonly {
    machine: MachineId
    sessions: Session[] | null
    terminals: Terminal[] | null
  }[],
  machinesKnown: boolean,
): Set<string> {
  const present = new Set<string>()
  const unknown = new Set<string>()
  const prefixes = new Set<string>()
  const read: MachineList[] = []
  const terminalsIn = new Map<MachineId, Terminal[]>()
  for (const { machine, sessions, terminals } of lists) {
    const prefix = keyPrefix(machine)
    prefixes.add(prefix)
    if (sessions === null || terminals === null) unknown.add(prefix)
    if (sessions !== null) read.push({ machine, sessions })
    terminalsIn.set(machine, terminals ?? [])
  }
  const workersMayCome = read.length < lists.length || !machinesKnown
  for (const { machine, sessions, workersOf } of rostersOf(read, () => false)) {
    const prefix = keyPrefix(machine)
    present.add(prefix + PINNED_KEY)
    present.add(prefix + TERMINALS_KEY)
    for (const s of STATUS_ORDER) present.add(`${prefix}st:${s}`)
    const byProject: Prefs = { groupBy: 'project', sortBy: 'added', collapsed: [] }
    const terminals = terminalsIn.get(machine)
    const tree = buildTree(sessions, null, byProject, NO_FILTER, machine, workersOf, terminals)
    const inUse = [...Object.values(tree.keysOf), ...Object.values(tree.keysOfTerminals)]
    for (const k of inUse.flat()) present.add(k)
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
