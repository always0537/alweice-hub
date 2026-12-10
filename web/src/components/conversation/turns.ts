// A conversation's items laid out as turns, groups of tool calls and final answers. A plain
// function of the items: it reads no DOM, no clock and no state, and every position it gives is
// the item's index in `input.items`.
//
// The rules:
// - Turns. Every user message that was sent (`sent !== false`) starts a new turn; a message that
//   was not sent stays where it is, in the middle of the turn it falls in. Items before the first
//   user message make a turn of their own with `user: null`. A notice of kind `resumed` ends the
//   turn it falls in and becomes a separator; the next item starts a new stretch (a turn with
//   `user: null` unless it is a user message). A stretch with no items makes no turn.
// - Within a turn. The other notices go to `notices`, never to the middle. The final answer is
//   every assistant message after the turn's last call: a request, or a tool call that is not a
//   to-do update (`kind` `todos`), so to-dos updated after the answer leave it out; with no such
//   call, every assistant message of the turn. The rest goes to the middle, in order. The agent's
//   thinking is never a call: between answers it goes to the middle.
// - Groups. Read in the turn's own order (notices, assistant messages and unsent user messages
//   included): a group starts at a tool call (a to-do update too) and takes the tool calls,
//   requests and thinking that follow, up to the first item of another type; requests and
//   thinking at its end are given back. With two tool calls or more it is a group (the requests
//   and thinking inside it included), otherwise each item stands alone. The groups are the same
//   while the turn runs and after it ended; whether thinking is shown is the components' call.
// - The running turn is the last turn when `input.running`: its answer is empty (the text that
//   is still coming stays in the middle), its summary is worked out all the same, it lists no
//   changed files, and a group whose last call has no result yet points at that call (`current`).
// - Summaries count tool calls by kind (only kinds with at least one call), the calls that failed
//   (`ok === false`), the requests in the middle outside groups and the messages in the middle
//   (assistant messages and unsent user messages); thinking is never counted. A group's summary
//   counts only its tool calls. A turn whose middle holds nothing but thinking has no summary.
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
  /** What is hidden while the turn is folded. */
  middle: Entry[]
  /** Where the notices are. */
  notices: number[]
  /** The final answer (one message or more). */
  answer: number[]
  running: boolean
  /** `null` when the middle holds nothing but thinking (no summary row). */
  summary: Summary | null
  /** Always empty while the turn is running. */
  changedFiles: ChangedFile[]
}
export type Entry =
  /** Text, a request, an unsent message, thinking, a tool call on its own. */
  | { type: 'item'; index: number }
  /** `indexes` includes the requests and thinking between its tool calls. */
  | { type: 'group'; key: number; indexes: number[]; summary: Summary; current: number | null }
/** The line between two turns: a notice of kind `resumed`. */
export type Separator = { type: 'separator'; index: number }
export type Block = ({ type: 'turn' } & Turn) | Separator
/** The kinds a summary counts tool calls by, in the order a summary row lists them. */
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
  /** Requests in the middle outside groups. */
  requests: number
  /** Assistant messages and unsent user messages in the middle. */
  messages: number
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

const emptySummary = (): Summary => ({ counts: {}, requests: 0, messages: 0, failed: 0 })

const isStart = (item: Item): boolean => item.type === 'user' && item.sent !== false
const isSeparator = (item: Item): boolean => item.type === 'notice' && item.kind === 'resumed'
/** What a group takes after its first tool call. */
const inGroup = (item: Item): boolean =>
  item.type === 'tool' || item.type === 'request' || item.type === 'thinking'
/** What the final answer follows: to-do updates and thinking are not calls. */
const isCall = (item: Item): boolean =>
  item.type === 'request' || (item.type === 'tool' && item.kind !== 'todos')

/** One turn from its items' positions (in order, none of them a separator). */
function layoutTurn(items: Item[], stretch: number[], running: boolean): Turn {
  const user = isStart(items[stretch[0]]) ? stretch[0] : null
  const rest = user === null ? stretch : stretch.slice(1)

  let lastCall = -1
  rest.forEach((i, at) => {
    if (isCall(items[i])) lastCall = at
  })
  const answer = running
    ? []
    : rest.filter((i, at) => at > lastCall && items[i].type === 'assistant')
  const inAnswer = new Set(answer)

  const middle: Entry[] = []
  const notices: number[] = []
  const summary = emptySummary()
  for (let at = 0; at < rest.length;) {
    const i = rest[at]
    const item = items[i]
    if (item.type === 'notice') {
      notices.push(i)
      at += 1
      continue
    }
    if (inAnswer.has(i)) {
      at += 1
      continue
    }
    if (item.type === 'tool') {
      let end = at
      while (end + 1 < rest.length && inGroup(items[rest[end + 1]])) end += 1
      while (items[rest[end]].type !== 'tool') end -= 1
      const run = rest.slice(at, end + 1)
      countTools(items, run, summary)
      if (run.filter((r) => items[r].type === 'tool').length >= 2) {
        const groupSummary = emptySummary()
        countTools(items, run, groupSummary)
        const last = run[run.length - 1]
        const lastItem = items[last]
        const current = running && lastItem.type === 'tool' && lastItem.ok === null ? last : null
        middle.push({ type: 'group', key: run[0], indexes: run, summary: groupSummary, current })
      } else {
        for (const r of run) {
          middle.push({ type: 'item', index: r })
          if (items[r].type === 'request') summary.requests += 1
        }
      }
      at = end + 1
      continue
    }
    middle.push({ type: 'item', index: i })
    if (item.type === 'request') summary.requests += 1
    else if (item.type === 'assistant' || item.type === 'user') summary.messages += 1
    at += 1
  }

  return {
    key: stretch[0],
    user,
    middle,
    notices,
    answer,
    running,
    summary: middle.some((e) => e.type === 'group' || items[e.index].type !== 'thinking')
      ? summary
      : null,
    changedFiles: running ? [] : changedFiles(items, stretch),
  }
}

/** The items as turns and the separators between them, in order. */
export function layoutTurns(input: LayoutInput): Block[] {
  const { items } = input
  const parts: (number[] | Separator)[] = []
  let stretch: number[] = []
  const close = () => {
    if (stretch.length > 0) parts.push(stretch)
    stretch = []
  }
  items.forEach((item, i) => {
    if (isSeparator(item)) {
      close()
      parts.push({ type: 'separator', index: i })
      return
    }
    if (isStart(item)) close()
    stretch.push(i)
  })
  close()

  let lastTurn = -1
  parts.forEach((part, at) => {
    if (Array.isArray(part)) lastTurn = at
  })
  return parts.map((part, at): Block => {
    if (!Array.isArray(part)) return part
    return { type: 'turn', ...layoutTurn(items, part, input.running && at === lastTurn) }
  })
}
