// The sidebar's tree, worked out from Hub's session list in one pure function: everything the
// sidebar shows in an order, grouping, count or status light comes from `buildTree`, and the
// sidebar does not sort or group anything itself.
//
// Input: the sessions, the open conversation (`openId`, so a result shown there is not counted as
// one to look at), the view preferences and the filters above the list. Each session's status is
// worked out once, with `statusOf(s, openId)`; grouping, filtering and the lights use only that.
//
// Two ways to group:
// - by project: a project is a git repo (its main checkout and its worktrees together), or a
//   folder not in git (or not known yet) on its own. Under it, a workspace is one working folder.
//   A project with a single workspace (after filtering) has no workspace layer: `single` is it.
// - by status: one group per status, in `STATUS_ORDER`, empty ones left out.
// Pinned conversations leave their group for the "Pinned" section on top, newest pin first.
//
// Two ways to sort, the same in both modes: by when a session was added to Hub's list (its id,
// a ULID), or by when a prompt was last sent from Hub (`lastSentAt`, else the time in the id).
// Newest first; equal keys by id, newest first. A workspace and a project sort by their first
// card.
//
// The filters (status and search) apply before grouping, and `count` and `worst` describe what is
// left. `order`, `keysOf`, `counts` and `waiting` ignore the filters: they are worked out from the
// whole list.

import type { Session, SessionFolder } from '../../api'
import { STATUS_ORDER, statusOf, titleOf, type SessionStatus } from '../../sessions'
import { texts } from '../../texts'

export type GroupBy = 'project' | 'status'
export type SortBy = 'added' | 'lastSent'
export interface Prefs {
  groupBy: GroupBy
  sortBy: SortBy
  collapsed: string[]
}
export interface Filter {
  status: 'all' | 'waiting' | 'working'
  query: string
}

export interface Card {
  session: Session
  status: SessionStatus
  /** Whether the card's second line shows where it is (`where`): outside its project only. */
  showWhere: boolean
  /** `project[/subpath] · branch`; a folder not in git is its name alone. */
  where: string
}
export interface Workspace {
  /** `'ws:' + folder.key` */
  key: string
  icon: 'main' | 'worktree' | 'folder'
  /** The branch (or `detached @ sha`), after the subpath if any; a folder not in git: its name. */
  label: string
  /** The full path, and `Not on any branch` when detached; why git can't be read when it can't. */
  tip: string
  gitUnreadable: boolean
  missing: boolean
  /** The folder a new conversation here starts in. */
  newIn: string
  cards: Card[]
  collapsed: boolean
  count: number
  worst: SessionStatus
}
export interface Project {
  /** `'pj:' + repo.key`; a folder not in git (or not known yet): `'pj:' + folder.key`. */
  key: string
  name: string
  /** The parent folder's name when another project has the same name (from the whole list). */
  hint: string | null
  /** The only workspace, when there is one: the project's row stands for it. */
  single: Workspace | null
  /** All the project's row shows: its name, with the single workspace's label if any. */
  title: string
  /** Empty when `single` is set. */
  workspaces: Workspace[]
  collapsed: boolean
  count: number
  worst: SessionStatus
}
export interface StatusGroup {
  /** `'st:' + status` */
  key: string
  status: SessionStatus
  cards: Card[]
  collapsed: boolean
  count: number
}
export interface Pinned {
  key: 'pinned'
  cards: Card[]
  collapsed: boolean
  count: number
  worst: SessionStatus
}
export interface Tree {
  pinned: Pinned | null
  groups: Project[] | StatusGroup[]
  /** Every session id in the order shown, filters and search aside (the pinned ones first). */
  order: string[]
  /** The collapse keys each session id is under, outermost first, filters and search aside. */
  keysOf: Record<string, string[]>
  /** How many sessions have each status, filters and search aside. */
  counts: Record<SessionStatus, number>
  /** The ids in `order` whose status is `waiting`, in that order. */
  waiting: string[]
}

const PINNED_KEY = 'pinned'
const NO_FILTER: Filter = { status: 'all', query: '' }
const CROCKFORD = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'

/** The last part of a path, `/` and `\` both separating. */
function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

/** The name of the folder a path is in; `null` when there is none. */
function parentName(path: string): string | null {
  const parts = path.split(/[\\/]/).filter(Boolean)
  return parts.length >= 2 ? parts[parts.length - 2]! : null
}

/** The time in a ULID, in milliseconds; 0 for an id that is not a ULID. */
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

/** Whether git sees the folder: a main checkout or a worktree. */
function inGit(f: SessionFolder): boolean {
  return f.kind === 'main' || f.kind === 'worktree'
}

/** The branch, or `detached @ sha` when HEAD is detached. */
function branchText(f: SessionFolder): string {
  return f.branch ?? texts.detachedAt(f.head ?? '')
}

function projectKey(s: Session): string {
  return `pj:${s.folder.repo?.key ?? s.folder.key}`
}

function projectName(s: Session): string {
  return s.folder.repo?.name ?? baseName(s.cwd)
}

/** Where a conversation is, for its card outside its project. */
function whereOf(s: Session): string {
  const f = s.folder
  if (!inGit(f)) return baseName(s.cwd)
  const path = f.subpath !== null ? `${projectName(s)}/${f.subpath}` : projectName(s)
  return `${path} · ${branchText(f)}`
}

/** Newest first by the sort chosen; equal keys newest id first. */
function comparer(sortBy: SortBy): (a: Session, b: Session) => number {
  const byId = (a: Session, b: Session) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0)
  if (sortBy === 'added') return byId
  const key = (s: Session) => (s.lastSentAt !== null ? s.lastSentAt * 1000 : idTime(s.id))
  return (a, b) => key(b) - key(a) || byId(a, b)
}

/** Newest pin first; equal times newest id first. */
function byPin(a: Card, b: Card): number {
  const id = a.session.id < b.session.id ? 1 : a.session.id > b.session.id ? -1 : 0
  return (b.session.pinnedAt ?? 0) - (a.session.pinnedAt ?? 0) || id
}

/** The status, of those given, that most needs you. */
function worstOf(cards: Card[]): SessionStatus {
  let worst = STATUS_ORDER.length - 1
  for (const c of cards) worst = Math.min(worst, STATUS_ORDER.indexOf(c.status))
  return STATUS_ORDER[worst]!
}

function matches(card: Card, filter: Filter): boolean {
  if (filter.status !== 'all' && card.status !== filter.status) return false
  const q = filter.query.trim().toLowerCase()
  if (!q) return true
  const s = card.session
  return [titleOf(s), s.cwd, s.agentName, s.folder.branch ?? ''].some((x) =>
    x.toLowerCase().includes(q),
  )
}

/** Groups in the order first seen, keeping each group's items in their order. */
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

/** What the views need besides the session list, worked out once from the whole list. */
interface Context {
  cards: Card[]
  prefs: Prefs
  collapsed: Set<string>
  /** The hint of each project whose name another project has too. */
  hints: Map<string, string | null>
}

function workspaceOf(cards: Card[], ctx: Context): Workspace {
  const s = cards[0]!.session
  const f = s.folder
  const key = `ws:${f.key}`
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

/** The projects of the given cards, already sorted. */
function projectsOf(cards: Card[], ctx: Context): Project[] {
  return groupBy(cards, (c) => projectKey(c.session)).map((mine) => {
    const s = mine[0]!.session
    const key = projectKey(s)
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
      .filter((c) => c.status === status)
      .map((c) => ({ ...c, showWhere: true }))
    if (mine.length === 0) return []
    const key = `st:${status}`
    return [{ key, status, cards: mine, collapsed: ctx.collapsed.has(key), count: mine.length }]
  })
}

/** The pinned section and the groups, with the filter applied. */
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
          key: PINNED_KEY,
          cards: pinnedCards,
          collapsed: ctx.collapsed.has(PINNED_KEY),
          count: pinnedCards.length,
          worst: worstOf(pinnedCards),
        }
  const groups = ctx.prefs.groupBy === 'status' ? statusGroupsOf(rest, ctx) : projectsOf(rest, ctx)
  return { pinned, groups }
}

/** The cards of a group, top to bottom, with the collapse keys they are under. */
function walk(tree: Pick<Tree, 'pinned' | 'groups'>): [Card, string[]][] {
  const out: [Card, string[]][] = (tree.pinned?.cards ?? []).map((c) => [c, [PINNED_KEY]])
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

/** The hint of each project whose name another project (pinned ones included) has too. */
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

export function buildTree(
  sessions: Session[],
  openId: string | null,
  prefs: Prefs,
  filter: Filter,
): Tree {
  const compare = comparer(prefs.sortBy)
  const cards = sessions
    .map((s) => ({ session: s, status: statusOf(s, openId), showWhere: false, where: whereOf(s) }))
    .sort((a, b) => compare(a.session, b.session))
  const ctx: Context = {
    cards,
    prefs,
    collapsed: new Set(prefs.collapsed),
    hints: hintsOf(sessions),
  }

  const counts = Object.fromEntries(STATUS_ORDER.map((st) => [st, 0])) as Record<
    SessionStatus,
    number
  >
  for (const c of cards) counts[c.status]++

  const whole = walk(layout(ctx, NO_FILTER))
  const keysOf: Record<string, string[]> = {}
  for (const [c, keys] of whole) keysOf[c.session.id] = keys

  return {
    ...layout(ctx, filter),
    order: whole.map(([c]) => c.session.id),
    keysOf,
    counts,
    waiting: whole.filter(([c]) => c.status === 'waiting').map(([c]) => c.session.id),
  }
}
