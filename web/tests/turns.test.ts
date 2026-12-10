// A conversation's items laid out as turns and groups, and the diff rows behind the files a turn
// changed; plain functions, no component mounted.
import { describe, expect, it } from 'vitest'
import type { Item, ToolDiff, ToolItem, ToolKind } from '../src/api'
import { diffRows } from '../src/components/conversation/tools'
import {
  layoutTurns,
  type Block,
  type Summary,
  type Turn,
} from '../src/components/conversation/turns'

describe('diffRows', () => {
  it('diffRows caches by diff object', () => {
    const diff: ToolDiff = { path: 'a.rs', oldText: 'a\nb\n', newText: 'a\nc\n' }
    const first = diffRows(diff)
    expect(diffRows(diff)).toBe(first)
    expect(first).toEqual([
      { line: 'a', kind: 'ctx' },
      { line: 'b', kind: 'del' },
      { line: 'c', kind: 'add' },
    ])
    const same = { ...diff }
    expect(diffRows(same)).not.toBe(first)
    expect(diffRows(same)).toEqual(first)
    const created: ToolDiff = { path: 'b.rs', oldText: null, newText: 'x\ny\n' }
    expect(diffRows(created)).toEqual([
      { line: 'x', kind: 'add' },
      { line: 'y', kind: 'add' },
    ])
    expect(diffRows(created)).toBe(diffRows(created))
  })
})

const u = (text = 'hi', sent?: boolean): Item =>
  sent === undefined ? { type: 'user', text } : { type: 'user', text, sent }
const a = (text = 'ok'): Item => ({ type: 'assistant', text })
const t = (
  kind: ToolKind | null = 'read',
  ok: boolean | null = true,
  more: Partial<ToolItem> = {},
): Item => ({
  type: 'tool',
  title: 'Tool',
  ok,
  kind,
  ...more,
})
const r = (): Item => ({ type: 'request', kind: 'permission', title: 'Allow?', label: 'Allow' })
const n = (text = 'Note'): Item => ({ type: 'notice', text })
const R = (): Item => ({ type: 'notice', text: 'Resumed this conversation.', kind: 'resumed' })
const th = (text = 'Let me think.'): Item => ({ type: 'thinking', text, messageId: 'm1' })
const td = (ok: boolean | null = true): Item =>
  t('todos', ok, {
    todos: { op: 'replace', items: [{ id: '1', text: 'Plan', status: 'pending' }] },
  })

const layout = (items: Item[], running = false) => layoutTurns({ items, running })
const turns = (blocks: Block[]): Turn[] =>
  blocks.filter((b): b is { type: 'turn' } & Turn => b.type === 'turn')
const only = (items: Item[], running = false): Turn => {
  const all = turns(layout(items, running))
  expect(all).toHaveLength(1)
  return all[0]
}
const item = (index: number) => ({ type: 'item', index })
const summaryOf = (s: Partial<Summary>): Summary => ({
  counts: {},
  requests: 0,
  messages: 0,
  failed: 0,
  ...s,
})

describe('layoutTurns', () => {
  it('user messages start turns', () => {
    const blocks = layout([u(), a(), u(), a()])
    expect(blocks.map((b) => b.type)).toEqual(['turn', 'turn'])
    expect(turns(blocks).map((x) => [x.key, x.user])).toEqual([
      [0, 0],
      [2, 2],
    ])
    expect(turns(blocks).map((x) => x.answer)).toEqual([[1], [3]])

    expect(layout([])).toEqual([])

    const [first, second] = turns(layout([a(), u(), a()]))
    expect(first).toMatchObject({ key: 0, user: null, answer: [0], middle: [], summary: null })
    expect(second).toMatchObject({ key: 1, user: 1, answer: [2] })
  })

  it('not sent stays in the turn', () => {
    const turn = only([u(), t(), u('again', false), a()])
    expect(turn.user).toBe(0)
    expect(turn.middle).toEqual([item(1), item(2)])
    expect(turn.answer).toEqual([3])
    expect(turn.summary).toEqual(summaryOf({ counts: { reads: 1 }, messages: 1 }))
  })

  it('resumed separates turns', () => {
    const blocks = layout([u(), a(), R(), u(), a()])
    expect(blocks.map((b) => b.type)).toEqual(['turn', 'separator', 'turn'])
    expect(blocks[1]).toEqual({ type: 'separator', index: 2 })
    expect(turns(blocks).map((x) => [x.key, x.user])).toEqual([
      [0, 0],
      [3, 3],
    ])

    const after = layout([u(), a(), R(), a()])
    expect(after.map((b) => b.type)).toEqual(['turn', 'separator', 'turn'])
    expect(after[2]).toMatchObject({ key: 3, user: null, answer: [3] })

    const leading = layout([R(), u()])
    expect(leading.map((b) => b.type)).toEqual(['separator', 'turn'])
    expect(leading[1]).toMatchObject({ key: 1, user: 1 })

    const twice = layout([u(), R(), R(), u()])
    expect(twice.map((b) => b.type)).toEqual(['turn', 'separator', 'separator', 'turn'])

    const all = turns(layout([u(), t(), R(), n(), t(), a()]))
    for (const turn of all) {
      expect(turn.notices).not.toContain(2)
      expect(JSON.stringify(turn.middle)).not.toContain('"index":2')
    }
    expect(all[1]).toMatchObject({
      key: 3,
      user: null,
      notices: [3],
      middle: [item(4)],
      answer: [5],
    })
  })

  it('notices stay out of the middle', () => {
    const turn = only([u(), t(), t(), n(), a()])
    expect(turn.notices).toEqual([3])
    expect(turn.middle).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
    ])
    expect(turn.answer).toEqual([4])

    const split = only([u(), t(), n(), t(), a()])
    expect(split.middle).toEqual([item(1), item(3)])
    expect(split.notices).toEqual([2])

    // A notice alone does not make a middle.
    const quiet = only([u(), n(), a()])
    expect(quiet).toMatchObject({ middle: [], notices: [1], answer: [2], summary: null })
  })

  it('the answer is what follows the last tool or request', () => {
    const turn = only([u(), a(), t(), a(), a()])
    expect(turn.answer).toEqual([3, 4])
    expect(turn.middle).toEqual([item(1), item(2)])

    expect(only([u(), a(), t()]).answer).toEqual([])
    expect(only([u(), a(), r()]).answer).toEqual([])

    const plain = only([u(), a(), a()])
    expect(plain).toMatchObject({ answer: [1, 2], middle: [], summary: null })
  })

  it('consecutive tools group', () => {
    const tools = summaryOf({ counts: { reads: 3 } })
    expect(only([u(), t(), t(), t(), a()]).middle).toEqual([
      { type: 'group', key: 1, indexes: [1, 2, 3], summary: tools, current: null },
    ])

    expect(only([u(), t(), a()]).middle).toEqual([item(1)])

    const withRequest = only([u(), t(), r(), t(), a()])
    expect(withRequest.middle).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2, 3],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
    ])
    expect(withRequest.summary).toEqual(summaryOf({ counts: { reads: 2 } }))

    const trailing = only([u(), t(), t(), r(), a()])
    expect(trailing.middle).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
      item(3),
    ])

    const leading = only([u(), r(), t(), t(), a()])
    expect(leading.middle).toEqual([
      item(1),
      {
        type: 'group',
        key: 2,
        indexes: [2, 3],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
    ])

    expect(only([u(), t(), r(), a()]).middle).toEqual([item(1), item(2)])

    // Text and unsent messages end a group too.
    expect(only([u(), t(), a(), t(), a()]).middle).toEqual([item(1), item(2), item(3)])
    expect(only([u(), t(), u('x', false), t(), a()]).middle).toEqual([item(1), item(2), item(3)])
  })

  it('summaries count calls, requests and messages', () => {
    const kinds: [ToolKind | null | undefined, keyof Summary['counts']][] = [
      ['edit', 'edits'],
      ['write', 'edits'],
      ['delete', 'deletions'],
      ['move', 'moves'],
      ['execute', 'commands'],
      ['read', 'reads'],
      ['search', 'searches'],
      ['web_search', 'webSearches'],
      ['fetch', 'fetches'],
      ['agent', 'agents'],
      ['skill', 'skills'],
      ['todos', 'taskUpdates'],
      ['think', 'tools'],
      ['switch_mode', 'tools'],
      ['other', 'tools'],
      [null, 'tools'],
      [undefined, 'tools'],
    ]
    for (const [kind, key] of kinds) {
      const tool: Item = { type: 'tool', title: 'Tool', ok: true }
      if (kind !== undefined) tool.kind = kind
      expect(only([u(), tool, a()]).summary).toEqual(summaryOf({ counts: { [key]: 1 } }))
    }

    const turn = only([
      u(),
      a(), // 1: message
      t('edit'), // 2
      r(), // 3: inside the group
      t('write', false), // 4
      t('execute'), // 5
      a(), // 6: message
      r(), // 7: a request on its own
      t('read', false), // 8
      u('x', false), // 9: message
      t('think'), // 10
      a(), // 11: answer
    ])
    expect(turn.middle).toEqual([
      item(1),
      {
        type: 'group',
        key: 2,
        indexes: [2, 3, 4, 5],
        summary: summaryOf({ counts: { edits: 2, commands: 1 }, failed: 1 }),
        current: null,
      },
      item(6),
      item(7),
      item(8),
      item(9),
      item(10),
    ])
    expect(turn.answer).toEqual([11])
    expect(turn.summary).toEqual({
      counts: { edits: 2, commands: 1, reads: 1, tools: 1 },
      requests: 1,
      messages: 3,
      failed: 2,
    })
    expect(Object.keys(turn.summary!.counts)).not.toContain('deletions')
  })

  it('the running turn keeps its text and shows the current call', () => {
    const items = [u(), t(), a(), u(), a(), t(), t('read', null), a()]
    const [done, live] = turns(layout(items, true))
    expect(done).toMatchObject({ running: false, answer: [2] })
    expect(live.running).toBe(true)
    expect(live.answer).toEqual([])
    expect(live.changedFiles).toEqual([])
    expect(live.middle).toEqual([
      item(4),
      {
        type: 'group',
        key: 5,
        indexes: [5, 6],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: 6,
      },
      item(7),
    ])
    expect(live.summary).toEqual(summaryOf({ counts: { reads: 2 }, messages: 2 }))

    const finished = only([u(), t(), t('read', false)], true)
    expect(finished.middle).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { reads: 2 }, failed: 1 }),
        current: null,
      },
    ])

    // The running turn is the last turn, even after a separator.
    const resumed = layout([u(), t(), t('read', null), R()], true)
    expect(resumed.map((b) => b.type)).toEqual(['turn', 'separator'])
    expect(resumed[0]).toMatchObject({ running: true, answer: [] })

    const stopped = turns(layout(items, false))
    expect(stopped.every((x) => !x.running)).toBe(true)
    expect(stopped[1].middle).toEqual([
      item(4),
      {
        type: 'group',
        key: 5,
        indexes: [5, 6],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
    ])
    expect(stopped[1].answer).toEqual([7])
  })

  it('changed files of a turn', () => {
    const edit1: ToolDiff = { path: 'a.rs', oldText: 'a\nb\nc\n', newText: 'a\nB\nc\nd\n' }
    const edit2: ToolDiff = { path: 'a.rs', oldText: 'x\ny\n', newText: 'x\n' }
    const write: ToolDiff = { path: 'b.rs', oldText: null, newText: 'one\ntwo\nthree\n' }
    const items: Item[] = [
      u(),
      t('edit', true, { title: 'Edit a.rs', target: 'a.rs', diff: edit1 }), // 1
      t('edit', true, { title: 'Edit a.rs', target: 'a.rs', diff: edit2 }), // 2
      t('write', true, { title: 'Write b.rs', target: 'b.rs', diff: write }), // 3
      t('edit', false, {
        title: 'Edit c.rs',
        target: 'c.rs',
        diff: { path: 'c.rs', oldText: 'c', newText: 'C' },
      }), // 4
      t('edit', null, {
        title: 'Edit d.rs',
        target: 'd.rs',
        diff: { path: 'd.rs', oldText: 'd', newText: 'D' },
      }), // 5
      t('delete', true, { title: 'Delete e.rs', target: 'e.rs' }), // 6
      t('move', true, { title: 'Move' }), // 7
      t('execute', true, { title: 'Run ls', target: 'ls' }), // 8
      a(),
    ]
    const sum = (d: ToolDiff, kind: 'add' | 'del') =>
      diffRows(d).filter((row) => row.kind === kind).length
    expect(only(items).changedFiles).toEqual([
      {
        path: 'a.rs',
        added: sum(edit1, 'add') + sum(edit2, 'add'),
        removed: sum(edit1, 'del') + sum(edit2, 'del'),
        diffs: [1, 2],
      },
      { path: 'b.rs', added: 3, removed: 0, diffs: [3] },
      { path: 'e.rs', added: null, removed: null, diffs: [] },
    ])
    expect(sum(edit1, 'add') + sum(edit2, 'add')).toBe(2)
    expect(sum(edit1, 'del') + sum(edit2, 'del')).toBe(2)

    // One change of a path with a diff and one without: no line counts, only the diff's position.
    const mixed = only([
      u(),
      t('edit', true, { target: 'a.rs', diff: edit1 }),
      t('write', true, { target: 'a.rs' }),
      t('edit', true, { target: 'a.rs', diff: edit2 }),
    ])
    expect(mixed.changedFiles).toEqual([
      { path: 'a.rs', added: null, removed: null, diffs: [1, 3] },
    ])

    // The diff's path wins over the target.
    const moved = only([
      u(),
      t('edit', true, { target: 'old.rs', diff: { ...write, path: 'new.rs' } }),
    ])
    expect(moved.changedFiles.map((f) => f.path)).toEqual(['new.rs'])

    // Each turn lists its own files; the running turn lists none.
    const [first, second] = turns(
      layout(
        [u(), t('delete', true, { target: 'x.rs' }), u(), t('delete', true, { target: 'y.rs' })],
        true,
      ),
    )
    expect(first.changedFiles.map((f) => f.path)).toEqual(['x.rs'])
    expect(second.changedFiles).toEqual([])
  })

  it('layoutTurns is pure', () => {
    const items = [
      t(),
      u(),
      a(),
      t('edit', true, { diff: { path: 'a.rs', oldText: 'a\n', newText: 'b\n' } }),
      r(),
      t('execute', null),
      n(),
      R(),
      u('x', false),
      a(),
      th(),
      t('execute'),
      th(),
      td(),
      a(),
      td(),
    ]
    const before = structuredClone(items)
    for (const running of [true, false]) {
      const first = layout(items, running)
      expect(layout(items, running)).toEqual(first)
    }
    expect(items).toEqual(before)
  })

  it('thinking stays inside a group', () => {
    const turn = only([u(), t('execute'), th(), t('execute'), a()])
    expect(turn.middle).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2, 3],
        summary: summaryOf({ counts: { commands: 2 } }),
        current: null,
      },
    ])
    expect(turn.summary).toEqual(summaryOf({ counts: { commands: 2 } }))
    expect(turn.answer).toEqual([4])
  })

  it('trailing thinking leaves the group', () => {
    const group = (current: number | null) => ({
      type: 'group',
      key: 1,
      indexes: [1, 2],
      summary: summaryOf({ counts: { commands: 2 } }),
      current,
    })
    const done = only([u(), t('execute'), t('execute'), th(), a()])
    expect(done.middle).toEqual([group(null), item(3)])
    expect(done.answer).toEqual([4])

    const live = only([u(), t('execute'), t('execute', null), th(), a()], true)
    expect(live.middle).toEqual([group(2), item(3), item(4)])
  })

  it('thinking is never counted', () => {
    const alone = only([u(), th(), a()])
    expect(alone).toMatchObject({ summary: null, middle: [item(1)], answer: [2] })

    const between = only([u(), th(), a(), th(), a()])
    expect(between).toMatchObject({ summary: null, middle: [item(1), item(3)], answer: [2, 4] })

    const withTool = only([u(), th(), t('execute'), a()])
    expect(withTool.summary).toEqual({
      counts: { commands: 1 },
      requests: 0,
      messages: 0,
      failed: 0,
    })
  })

  it('thinking around a single tool', () => {
    const turn = only([u(), th(), t('execute'), th(), a()])
    expect(turn.middle).toEqual([item(1), item(2), item(3)])
    expect(turn.summary).toEqual(summaryOf({ counts: { commands: 1 } }))
    expect(turn.answer).toEqual([4])
  })

  it('to-do updates do not end the answer', () => {
    const after = only([u(), t('execute'), a(), td()])
    expect(after.answer).toEqual([2])
    expect(after.middle).toEqual([item(1), item(3)])
    expect(after.summary?.counts).toEqual({ commands: 1, taskUpdates: 1 })

    const onlyTodos = only([u(), a(), td()])
    expect(onlyTodos.answer).toEqual([1])
    expect(onlyTodos.middle).toEqual([item(2)])
    expect(onlyTodos.summary?.counts).toEqual({ taskUpdates: 1 })

    // Groups still take a to-do update as a tool call.
    const grouped = only([u(), t('execute'), td(), a()])
    expect(grouped.middle).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { commands: 1, taskUpdates: 1 } }),
        current: null,
      },
    ])
    expect(grouped.answer).toEqual([3])

    // A request is still a call.
    expect(only([u(), a(), r(), td()]).answer).toEqual([])

    // A failed to-do update is not a call either.
    const failed = only([u(), a(), td(false)])
    expect(failed.answer).toEqual([1])
    expect(failed.summary).toEqual(summaryOf({ counts: { taskUpdates: 1 }, failed: 1 }))
  })
})
