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
    expect(turns(blocks).map((x) => x.entries)).toEqual([[item(1)], [item(3)]])

    expect(layout([])).toEqual([])

    const [first, second] = turns(layout([a(), u(), a()]))
    expect(first).toMatchObject({ key: 0, user: null, entries: [item(0)] })
    expect(second).toMatchObject({ key: 1, user: 1, entries: [item(2)] })
  })

  it('a turn lists what follows the user message in order', () => {
    const blocks = layout([u(), a(), t(), t(), a(), t(), a(), n()])
    expect(blocks).toEqual([
      {
        type: 'turn',
        key: 0,
        user: 0,
        entries: [
          item(1),
          {
            type: 'group',
            key: 2,
            indexes: [2, 3],
            summary: summaryOf({ counts: { reads: 2 } }),
            current: null,
          },
          item(4),
          item(5),
          item(6),
          item(7),
        ],
        running: false,
        changedFiles: [],
      },
    ])
  })

  it('not sent stays in the turn', () => {
    const turn = only([u(), t(), u('again', false), a()])
    expect(turn.user).toBe(0)
    expect(turn.entries).toEqual([item(1), item(2), item(3)])
  })

  it('a mid-turn message stays in the turn and splits its groups', () => {
    const mid = (text = 'Use plan B'): Item => ({ type: 'user', text, midTurn: true })
    const edit = (path: string): Item =>
      t('edit', true, { target: path, diff: { path, oldText: 'a\n', newText: 'b\n' } })
    const items = [u(), edit('a.rs'), edit('b.rs'), mid(), edit('a.rs'), t(), mid('And C'), a()]
    const turn = only(items)
    expect(turn.user).toBe(0)
    expect(turn.entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { edits: 2 } }),
        current: null,
      },
      item(3),
      {
        type: 'group',
        key: 4,
        indexes: [4, 5],
        summary: summaryOf({ counts: { edits: 1, reads: 1 } }),
        current: null,
      },
      item(6),
      item(7),
    ])
    expect(turn.changedFiles).toEqual([
      { path: 'a.rs', added: 2, removed: 2, diffs: [1, 4] },
      { path: 'b.rs', added: 1, removed: 1, diffs: [2] },
    ])
    expect(turns(layout([...items, u('next')])).map((x) => x.user)).toEqual([0, 8])
  })

  it('a mid-turn message that comes first starts no turn of its own', () => {
    const [first, second] = turns(layout([{ type: 'user', text: 'x', midTurn: true }, a(), u()]))
    expect(first).toMatchObject({ key: 0, user: null, entries: [item(0), item(1)] })
    expect(second).toMatchObject({ key: 2, user: 2, entries: [] })
  })

  it('consecutive tools group', () => {
    const tools = summaryOf({ counts: { reads: 3 } })
    expect(only([u(), t(), t(), t(), a()]).entries).toEqual([
      { type: 'group', key: 1, indexes: [1, 2, 3], summary: tools, current: null },
      item(4),
    ])

    expect(only([u(), t(), a()]).entries).toEqual([item(1), item(2)])

    const withRequest = only([u(), t(), r(), t(), a()])
    expect(withRequest.entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2, 3],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
      item(4),
    ])

    const trailing = only([u(), t(), t(), r(), a()])
    expect(trailing.entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
      item(3),
      item(4),
    ])

    const leading = only([u(), r(), t(), t(), a()])
    expect(leading.entries).toEqual([
      item(1),
      {
        type: 'group',
        key: 2,
        indexes: [2, 3],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
      item(4),
    ])

    expect(only([u(), t(), r(), a()]).entries).toEqual([item(1), item(2), item(3)])

    expect(only([u(), t(), a(), t(), a()]).entries).toEqual([item(1), item(2), item(3), item(4)])
    expect(only([u(), t(), u('x', false), t(), a()]).entries).toEqual([
      item(1),
      item(2),
      item(3),
      item(4),
    ])
    expect(only([u(), t(), n(), t(), a()]).entries).toEqual([item(1), item(2), item(3), item(4)])

    expect(only([u(), t('execute'), td(), a()]).entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { commands: 1, taskUpdates: 1 } }),
        current: null,
      },
      item(3),
    ])
  })

  it('group summaries count calls by kind', () => {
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
      const tool = (): Item => {
        const made: Item = { type: 'tool', title: 'Tool', ok: true }
        if (kind !== undefined) made.kind = kind
        return made
      }
      const entry = only([u(), tool(), tool(), a()]).entries[0]
      expect(entry).toMatchObject({ type: 'group', summary: summaryOf({ counts: { [key]: 2 } }) })
    }

    const failed = only([u(), t('edit'), r(), t('write', false), t('execute', false), a()])
    expect(failed.entries[0]).toMatchObject({
      type: 'group',
      summary: summaryOf({ counts: { edits: 2, commands: 1 }, failed: 2 }),
    })
  })

  it('a question for the user stands alone, other team tools are grouped', () => {
    const team = (target: string) => t('team', true, { target })
    const { entries } = only([u(), t('read'), t('read'), team('ask_user'), team('list_agents'), team('end_worker'), a()])
    expect(entries.slice(0, 3)).toMatchObject([
      { type: 'group', indexes: [1, 2] },
      { type: 'item', index: 3 },
      { type: 'group', indexes: [4, 5], summary: { counts: { tools: 2 } } },
    ])
  })

  it('a picture card stands alone', () => {
    const id = '0'.repeat(32)
    const pic = (ok: boolean | null = true, shown: string | null = id): Item =>
      t('picture', ok, { picture: { id: shown, path: 'C:\\d\\flow.html', title: 'Flow' } })
    const reads = (key: number, indexes: number[]) => ({
      type: 'group',
      key,
      indexes,
      summary: summaryOf({ counts: { reads: 2 } }),
      current: null,
    })

    expect(only([u(), t('write'), pic(), t('read'), t('read')]).entries).toEqual([
      item(1),
      item(2),
      reads(3, [3, 4]),
    ])
    expect(only([u(), t('read'), t('read'), pic()]).entries).toEqual([reads(1, [1, 2]), item(3)])
    expect(only([u(), pic(), th(), pic()]).entries).toEqual([item(1), item(2), item(3)])
    for (const other of [pic(false, null), pic(true, null), pic(null, null)]) {
      expect(only([u(), t('read'), other, t('read')]).entries).toEqual([
        item(1),
        item(2),
        item(3),
      ])
      expect(only([u(), t('read'), t('read'), other, t('read'), t('read')]).entries).toEqual([
        reads(1, [1, 2]),
        item(3),
        reads(4, [4, 5]),
      ])
    }
    for (const entry of only([u(), t('read'), r(), t('read'), pic(), t('edit')]).entries) {
      if (entry.type === 'group') expect(entry.summary).toEqual(summaryOf({ counts: { reads: 2 } }))
    }
  })

  it('the running turn keeps its text and shows the current call', () => {
    const items = [u(), t(), a(), u(), a(), t(), t('read', null), a()]
    const [done, live] = turns(layout(items, true))
    expect(done).toMatchObject({ running: false, entries: [item(1), item(2)] })
    expect(live.running).toBe(true)
    expect(live.changedFiles).toEqual([])
    expect(live.entries).toEqual([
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

    const finished = only([u(), t(), t('read', false)], true)
    expect(finished.entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { reads: 2 }, failed: 1 }),
        current: null,
      },
    ])

    const stopped = turns(layout(items, false))
    expect(stopped.every((x) => !x.running)).toBe(true)
    expect(stopped[1].entries).toEqual([
      item(4),
      {
        type: 'group',
        key: 5,
        indexes: [5, 6],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
      item(7),
    ])
  })

  it('changed files of a turn', () => {
    const edit1: ToolDiff = { path: 'a.rs', oldText: 'a\nb\nc\n', newText: 'a\nB\nc\nd\n' }
    const edit2: ToolDiff = { path: 'a.rs', oldText: 'x\ny\n', newText: 'x\n' }
    const write: ToolDiff = { path: 'b.rs', oldText: null, newText: 'one\ntwo\nthree\n' }
    const items: Item[] = [
      u(),
      t('edit', true, { title: 'Edit a.rs', target: 'a.rs', diff: edit1 }),
      t('edit', true, { title: 'Edit a.rs', target: 'a.rs', diff: edit2 }),
      t('write', true, { title: 'Write b.rs', target: 'b.rs', diff: write }),
      t('edit', false, {
        title: 'Edit c.rs',
        target: 'c.rs',
        diff: { path: 'c.rs', oldText: 'c', newText: 'C' },
      }),
      t('edit', null, {
        title: 'Edit d.rs',
        target: 'd.rs',
        diff: { path: 'd.rs', oldText: 'd', newText: 'D' },
      }),
      t('delete', true, { title: 'Delete e.rs', target: 'e.rs' }),
      t('move', true, { title: 'Move' }),
      t('execute', true, { title: 'Run ls', target: 'ls' }),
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

    const mixed = only([
      u(),
      t('edit', true, { target: 'a.rs', diff: edit1 }),
      t('write', true, { target: 'a.rs' }),
      t('edit', true, { target: 'a.rs', diff: edit2 }),
    ])
    expect(mixed.changedFiles).toEqual([
      { path: 'a.rs', added: null, removed: null, diffs: [1, 3] },
    ])

    const moved = only([
      u(),
      t('edit', true, { target: 'old.rs', diff: { ...write, path: 'new.rs' } }),
    ])
    expect(moved.changedFiles.map((f) => f.path)).toEqual(['new.rs'])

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
    expect(turn.entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2, 3],
        summary: summaryOf({ counts: { commands: 2 } }),
        current: null,
      },
      item(4),
    ])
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
    expect(done.entries).toEqual([group(null), item(3), item(4)])

    const live = only([u(), t('execute'), t('execute', null), th(), a()], true)
    expect(live.entries).toEqual([group(2), item(3), item(4)])
  })

  it('thinking around a single tool', () => {
    const turn = only([u(), th(), t('execute'), th(), a()])
    expect(turn.entries).toEqual([item(1), item(2), item(3), item(4)])
  })
})

describe('compaction (PRD-21)', () => {
  const c = (trigger: 'manual' | 'auto' = 'manual', state?: 'pending' | 'failed'): Item =>
    state === undefined ? { type: 'compaction', trigger } : { type: 'compaction', trigger, state }
  const indexesOf = (turn: Turn): number[] =>
    turn.entries.flatMap((e) => (e.type === 'item' ? [e.index] : e.indexes))

  it('compactions with a state make no entry', () => {
    expect(only([u(), a(), c('manual', 'pending')], true).entries).toEqual([item(1)])
    expect(only([u('/compact'), c('manual')]).entries).toEqual([item(1)])
    const failed = only([u(), c('auto', 'failed'), a()])
    expect(failed.entries).toEqual([item(2)])
    expect(indexesOf(failed)).not.toContain(1)

    const all = turns(layout([u('/compact'), c('manual'), u('next'), c('auto', 'failed'), a()]))
    expect(all.map((turn) => [turn.key, turn.user])).toEqual([
      [0, 0],
      [2, 2],
    ])
    expect(all[1].entries).toEqual([item(4)])
    const seen = all.flatMap(indexesOf)
    expect(new Set(seen).size).toBe(seen.length)
  })

  it('hidden compactions do not split a group', () => {
    const three = summaryOf({ counts: { reads: 3 } })
    expect(only([u(), t(), t(), c('auto', 'failed'), t(), a()]).entries).toEqual([
      { type: 'group', key: 1, indexes: [1, 2, 4], summary: three, current: null },
      item(5),
    ])
    expect(only([u(), t(), t(), c('auto', 'pending'), t('read', null)], true).entries).toEqual([
      { type: 'group', key: 1, indexes: [1, 2, 4], summary: three, current: 4 },
    ])
    expect(only([u(), t(), t(), c('auto'), t(), a()]).entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 2],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
      item(3),
      item(4),
      item(5),
    ])
    expect(only([u(), t(), c('auto', 'failed'), t()]).entries).toEqual([
      {
        type: 'group',
        key: 1,
        indexes: [1, 3],
        summary: summaryOf({ counts: { reads: 2 } }),
        current: null,
      },
    ])
  })
})
