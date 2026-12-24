// A conversation's items laid out as turns and groups of tool calls. A plain function of the
// items: it reads no DOM, no clock and no state, and every position it gives is the item's index
// in `input.items`.
//
// The rules:
// - Turns. Every user message that was sent (`sent !== false`) starts a new turn, unless the agent
//   read it while it worked (`midTurn`, PRD-49); that one, like a message that was not sent, stays
//   where it is, in the turn it falls in. Items before the first message that starts a turn make a
//   turn of their own with `user: null`.
// - Within a turn. A turn is its user message and then `entries`: everything else, in the order
//   it came (text, mid-turn and unsent messages, requests, thinking, notices, tool calls alone and
//   groups of tool calls). Notices are entries like any other item. Nothing is folded away when the turn
//   ends (PRD-18 decision 1).
// - Groups. Read in the turn's own order: a group starts at a tool call (a to-do update too) and
//   takes the tool calls, requests and thinking that follow, up to the first item of another type
//   (a notice, an assistant message, a mid-turn or unsent user message); requests and thinking at its end
//   are given back. With two tool calls or more it is a group (the requests and thinking inside it
//   included), otherwise each item stands alone. The groups are the same while the turn runs and
//   after it ended; whether thinking is shown is the components' call.
// - A compaction with a `state` (pending or failed) is as if it were not there: it makes no entry
//   and does not split a group; a compaction that succeeded splits a group like any item that is
//   not a call (PRD-21).
// - A picture card (a tool call of kind `picture`, whatever its state) always stands alone: it is
//   never taken into a group and splits one like any item that is not a call, so the calls before
//   and after it are grouped by the rules above (PRD-24 decision 12: the agent writes the file
//   just before, and a folded group would hide the picture). A group's summary never counts it.
// - The running turn is the last turn when `input.running`: it lists no changed files, and a
//   group whose last call has no result yet points at that call (`current`).
// - A group's summary counts its tool calls by kind (only kinds with at least one call) and the
//   calls that failed (`ok === false`); requests and thinking in it are never counted.
// - Changed files are the turn's edit, write, delete and move calls that succeeded (`ok === true`),
//   by the diff's path or else the call's target (a call with neither is left out). Calls on the
//   same path are merged, in the order the paths first appear: lines added and removed are the
//   sums of their `diffRows`, or `null` when any of them has no diff.
import type { Item, ToolItem, ToolKind } from '../../api'
import { diffRows } from './tools'

export interface LayoutInput {
  items: Item[]
  /** Whether the last turn is still running: live && view.turnRunning */
  running: boolean
}
export type Turn = {
  /** Where the turn's first item is in `items`. */
  key: number
  /** Where the user message is; `null` for a turn that does not start with one. */
  user: number | null
  /**
   * Everything but the user message, in order: text, mid-turn and unsent messages, requests,
   * thinking, notices, tool calls on their own and groups of tool calls.
   */
  entries: Entry[]
  running: boolean
  /** Always empty while the turn is running. */
  changedFiles: ChangedFile[]
}
export type Entry =
  /** Text, a request, a mid-turn or unsent message, thinking, a notice, a tool call on its own. */
  | { type: 'item'; index: number }
  /** `indexes` includes the requests and thinking between its tool calls. */
  | { type: 'group'; key: number; indexes: number[]; summary: Summary; current: number | null }
export type Block = { type: 'turn' } & Turn
/** The kinds a group's summary counts tool calls by, in the order its row lists them. */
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
  /** Tool calls only; a kind with no calls has no key. */
  counts: Partial<Record<SummaryKind, number>>
  failed: number
}
export interface ChangedFile {
  path: string
  /** `null` when a change has no diff (only the path is shown). */
  added: number | null
  removed: number | null
  /** Where this turn's tool calls with a diff of this file are, in time order. */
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

/** The files the turn's successful edit, write, delete and move calls changed. */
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
/** A compaction that is still running or failed: nothing shows it (PRD-21). */
const hidden = (item: Item): boolean => item.type === 'compaction' && item.state !== undefined
/** A picture card (PRD-24 I8), whatever its state. */
export const isPicture = (item: Item): boolean => item.type === 'tool' && item.kind === 'picture'
/** A tool call a group can take: any but a picture card. */
const isGroupable = (item: Item): boolean => item.type === 'tool' && !isPicture(item)
/** What a group takes after its first tool call. */
const inGroup = (item: Item): boolean =>
  isGroupable(item) || item.type === 'request' || item.type === 'thinking'

/** One turn from its items' positions (in order). */
function layoutTurn(items: Item[], stretch: number[], running: boolean): Turn {
  const user = isStart(items[stretch[0]]) ? stretch[0] : null
  // A compaction with a state (pending or failed) is as if it were not there.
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

/** The items as turns, in order. */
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
