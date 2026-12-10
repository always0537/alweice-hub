// Search in a conversation (PRD-11): what text is searched, how a query matches it, and which
// match stays current as the conversation grows.
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Item } from '../src/api'
import {
  escapeForRegExp,
  findMatches,
  keepCurrent,
  segmentsOf,
  type Match,
} from '../src/components/conversation/find'
import { todoChangeText, type TodoChange } from '../src/components/conversation/todos'
import { md } from '../src/markdown'

afterEach(() => {
  vi.restoreAllMocks()
})

const u = (text: string, sent?: boolean): Item => ({ type: 'user', text, sent })
const a = (text: string): Item => ({ type: 'assistant', text })
const tool = (over: Record<string, unknown> = {}): Item =>
  ({
    type: 'tool',
    title: 'Run cargo test',
    ok: false,
    kind: 'execute',
    target: 'cargo test',
    input: '{"command":"cargo test"}',
    output: 'failed output',
    diff: { path: 'a.rs', oldText: 'old', newText: 'new' },
    truncated: false,
    ...over,
  }) as Item
const req = (title: string, label: string | null): Item =>
  ({ type: 'request', kind: 'permission', title, label }) as Item
const n = (text: string): Item => ({ type: 'notice', text })

const none = new Map<number, TodoChange>()
const at = (m: Match) => [m.index, m.segment, m.start, m.end, m.nth]

describe('searchable text', () => {
  it('searchable text follows decision 15', () => {
    expect(segmentsOf(u('hello there'), null)).toEqual(['hello there'])
    // Not sent: only the text, never the Not sent label.
    expect(segmentsOf(u('hello there', false), null)).toEqual(['hello there'])

    // What the page shows, not the Markdown; not trimmed (the rendered paragraph ends in \n).
    expect(segmentsOf(a('Some **bold** [link](https://x.test) words.'), null)).toEqual([
      'Some bold link words.\n',
    ])
    const code = segmentsOf(a('Look:\n\n```rust\nfn main() {}\n```\n'), null)
    expect(code).toHaveLength(1)
    expect(code[0]).toContain('fn main() {}')
    expect(code[0]).not.toContain('rust')
    expect(code[0]).not.toContain('Copy code')

    // A tool with a kind: its whole target only.
    const long = 'x'.repeat(200)
    expect(segmentsOf(tool({ target: long }), null)).toEqual([long])
    const shown = segmentsOf(tool(), null)
    expect(shown).toEqual(['cargo test'])
    for (const hidden of ['Run', 'Failed', 'failed output', 'command', 'old', 'new', '+1']) {
      expect(shown.join('|')).not.toContain(hidden)
    }
    expect(segmentsOf(tool({ target: null }), null)).toEqual([])
    // Without a kind (an older item): its title.
    expect(segmentsOf(tool({ kind: null }), null)).toEqual(['Run cargo test'])
    expect(segmentsOf(tool({ kind: undefined }), null)).toEqual(['Run cargo test'])

    // A to-do call with a known change: the change row.
    const change: TodoChange = { type: 'one', verb: 'added', text: 'Write tests' }
    const todos = tool({ kind: 'todos', target: null, ok: true, diff: null })
    expect(segmentsOf(todos, change)).toEqual([todoChangeText(change)])
    expect(segmentsOf(todos, null)).toEqual([])

    expect(segmentsOf(req('Allow?', 'Allow once'), null)).toEqual(['Allow?', 'Allow once'])
    expect(segmentsOf(req('Allow?', null), null)).toEqual([])
    expect(segmentsOf(n('Failed: out of memory'), null)).toEqual(['Failed: out of memory'])
  })
})

describe('matching', () => {
  it('matching is literal and case-insensitive', () => {
    expect(findMatches([u('abc')], none, 'ABC').map(at)).toEqual([[0, 0, 0, 3, 0]])
    expect(findMatches([u('axb a.b')], none, 'a.b').map(at)).toEqual([[0, 0, 4, 7, 0]])
    for (const q of ['(', '\\', '[', '*', '-', 'a-b', '/', '$^', '{2}', 'x y']) {
      expect(() => findMatches([u('text')], none, q), q).not.toThrow()
    }
    expect(findMatches([u('a-b (c) [d] *e* \\f')], none, 'a-b').length).toBe(1)
    expect(findMatches([u('a-b (c) [d] *e* \\f')], none, '(c)').length).toBe(1)
    expect(findMatches([u('a-b (c) [d] *e* \\f')], none, '\\f').length).toBe(1)
    expect(new RegExp(escapeForRegExp('a-b c'), 'giu').test('A-B C')).toBe(true)
    expect(findMatches([u('abc')], none, '')).toEqual([])

    // Not across segments, nor across items.
    expect(findMatches([req('ab', 'cd')], none, 'bc')).toEqual([])
    expect(findMatches([u('ab'), u('cd')], none, 'bc')).toEqual([])

    // Ordered by item, segment and place; numbered within the item.
    const items = [u('x'), req('one ONE', 'one'), n('xone'), u('none'), a('One')]
    expect(findMatches(items, none, 'one').map(at)).toEqual([
      [1, 0, 0, 3, 0],
      [1, 0, 4, 7, 1],
      [1, 1, 0, 3, 2],
      [2, 0, 1, 4, 0],
      [3, 0, 1, 4, 0],
      [4, 0, 0, 3, 0],
    ])

    // Places are in the original string, also where lower-casing would change its length.
    expect(findMatches([u('İx ix')], none, 'ix').map(at)).toEqual([[0, 0, 3, 5, 0]])
  })
})

describe('the cache', () => {
  it('extraction is cached per item', () => {
    const render = vi.spyOn(md, 'render')
    const item = { type: 'assistant', text: 'one **two**' } as Item & { text: string }
    expect(segmentsOf(item, null)).toEqual(['one two\n'])
    expect(segmentsOf(item, null)).toEqual(['one two\n'])
    expect(render).toHaveBeenCalledTimes(1)

    // The same answer as it grows: worked out again, only it.
    const other = a('other')
    segmentsOf(other, null)
    expect(render).toHaveBeenCalledTimes(2)
    item.text = 'one **two** three'
    expect(findMatches([item, other], none, 'three').map(at)).toEqual([[0, 0, 8, 13, 0]])
    expect(render).toHaveBeenCalledTimes(3)

    // Another object with the same text is another item.
    segmentsOf(a('one **two** three'), null)
    expect(render).toHaveBeenCalledTimes(4)
  })
})

describe('the current match', () => {
  it('the current match stays put', () => {
    const items: Item[] = [u('x'), u('x'), u('x'), u('x'), u('x'), u('find find'), u('find')]
    const first = findMatches(items, none, 'find')
    // Current: item 5, its second match (nth 1), the 2nd of 3.
    const current = first[1]!
    expect([current.index, current.nth]).toEqual([5, 1])

    // More items, one before it with a match: still the same, its number in the list moves.
    const more: Item[] = [u('find'), ...items, u('find again')]
    const shifted = findMatches(more, none, 'find')
    const shiftedKey = { index: 6, nth: 1 }
    expect(keepCurrent(shiftedKey, shifted)).toBe(shifted[2])

    // Items appended after: same match, same i.
    const appended = findMatches([...items, u('find')], none, 'find')
    const kept = keepCurrent(current, appended)
    expect(kept && [kept.index, kept.nth]).toEqual([5, 1])
    expect(appended.indexOf(kept!)).toBe(1)

    // Gone: the first one after where it was.
    const fewer = [...items]
    fewer[5] = u('find only once')
    const after = keepCurrent(current, findMatches(fewer, none, 'find'))
    expect(after && [after.index, after.nth]).toEqual([6, 0])
    // Nothing after it: the first of all.
    const last = findMatches([u('find'), u('x')], none, 'find')
    const wrapped = keepCurrent({ index: 1, nth: 0 }, last)
    expect(wrapped && [wrapped.index, wrapped.nth]).toEqual([0, 0])
    // Nothing matches: none.
    expect(keepCurrent(current, [])).toBeNull()
  })
})
