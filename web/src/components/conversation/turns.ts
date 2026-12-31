import type { Item, ToolItem, ToolKind } from '../../api'
import { diffRows, isAskUser } from './tools'

export interface LayoutInput {
  items: Item[]
  running: boolean
}
export type Turn = {
  key: number
  user: number | null
  entries: Entry[]
  running: boolean
  changedFiles: ChangedFile[]
}
export type Entry =
  | { type: 'item'; index: number }
  | { type: 'group'; key: number; indexes: number[]; summary: Summary; current: number | null }
export type Block = { type: 'turn' } & Turn
export type SummaryKind =
  | 'edits'
  | 'deletions'
  | 'moves'
  | 'commands'
  | 'reads'
  | 'searches'
  | 'webSearches'
  | 'fetches'
  | 'agents'
  | 'skills'
  | 'taskUpdates'
  | 'tools'
export interface Summary {
  counts: Partial<Record<SummaryKind, number>>
  failed: number
}
export interface ChangedFile {
  path: string
  added: number | null
  removed: number | null
  diffs: number[]
}

const summaryKinds: Partial<Record<ToolKind, SummaryKind>> = {
  edit: 'edits',
  write: 'edits',
  delete: 'deletions',
  move: 'moves',
  execute: 'commands',
  read: 'reads',
  search: 'searches',
  web_search: 'webSearches',
  fetch: 'fetches',
  agent: 'agents',
  skill: 'skills',
  todos: 'taskUpdates',
}

function summaryKind(tool: ToolItem): SummaryKind {
  return (tool.kind && summaryKinds[tool.kind]) || 'tools'
}

function countTools(items: Item[], indexes: number[], summary: Summary): void {
  for (const i of indexes) {
    const item = items[i]
    if (item.type !== 'tool') continue
    const kind = summaryKind(item)
    summary.counts[kind] = (summary.counts[kind] ?? 0) + 1
    if (item.ok === false) summary.failed += 1
  }
}

const changeKinds: ReadonlySet<ToolKind> = new Set<ToolKind>(['edit', 'write', 'delete', 'move'])

function changedFiles(items: Item[], stretch: number[]): ChangedFile[] {
  const files = new Map<string, ChangedFile>()
  for (const i of stretch) {
    const item = items[i]
    if (item.type !== 'tool' || item.ok !== true || !item.kind || !changeKinds.has(item.kind))
      continue
    const path = item.diff?.path ?? item.target
    if (!path) continue
    let file = files.get(path)
    if (!file) {
      file = { path, added: 0, removed: 0, diffs: [] }
      files.set(path, file)
    }
    if (!item.diff) {
      file.added = null
      file.removed = null
      continue
    }
    file.diffs.push(i)
    if (file.added === null || file.removed === null) continue
    for (const row of diffRows(item.diff)) {
      if (row.kind === 'add') file.added += 1
      else if (row.kind === 'del') file.removed += 1
    }
  }
  return [...files.values()]
}

const emptySummary = (): Summary => ({ counts: {}, failed: 0 })

const isStart = (item: Item): boolean =>
  item.type === 'user' && item.sent !== false && !item.midTurn
const hidden = (item: Item): boolean => item.type === 'compaction' && item.state !== undefined
export const isPicture = (item: Item): boolean => item.type === 'tool' && item.kind === 'picture'
const isGroupable = (item: Item): boolean => item.type === 'tool' && !isPicture(item) && !isAskUser(item)
const inGroup = (item: Item): boolean =>
  isGroupable(item) || item.type === 'request' || item.type === 'thinking'

function layoutTurn(items: Item[], stretch: number[], running: boolean): Turn {
  const user = isStart(items[stretch[0]]) ? stretch[0] : null
  const rest = (user === null ? stretch : stretch.slice(1)).filter((i) => !hidden(items[i]))

  const entries: Entry[] = []
  for (let at = 0; at < rest.length;) {
    const i = rest[at]
    if (!isGroupable(items[i])) {
      entries.push({ type: 'item', index: i })
      at += 1
      continue
    }
    let end = at
    while (end + 1 < rest.length && inGroup(items[rest[end + 1]])) end += 1
    while (!isGroupable(items[rest[end]])) end -= 1
    const run = rest.slice(at, end + 1)
    if (run.filter((r) => items[r].type === 'tool').length >= 2) {
      const summary = emptySummary()
      countTools(items, run, summary)
      const last = run[run.length - 1]
      const lastItem = items[last]
      const current = running && lastItem.type === 'tool' && lastItem.ok === null ? last : null
      entries.push({ type: 'group', key: run[0], indexes: run, summary, current })
    } else {
      for (const r of run) entries.push({ type: 'item', index: r })
    }
    at = end + 1
  }

  return {
    key: stretch[0],
    user,
    entries,
    running,
    changedFiles: running ? [] : changedFiles(items, stretch),
  }
}

export function layoutTurns(input: LayoutInput): Block[] {
  const { items } = input
  const parts: number[][] = []
  let stretch: number[] = []
  const close = () => {
    if (stretch.length > 0) parts.push(stretch)
    stretch = []
  }
  items.forEach((item, i) => {
    if (isStart(item)) close()
    stretch.push(i)
  })
  close()

  return parts.map(
    (part, at): Block => ({
      type: 'turn',
      ...layoutTurn(items, part, input.running && at === parts.length - 1),
    }),
  )
}
