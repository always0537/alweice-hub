import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Item, Mail, Report, Session } from '../src/api'
import {
  escapeForRegExp,
  findMatches,
  keepCurrent,
  segmentElements,
  segmentTextNodes,
  segmentsOf,
  type Match,
} from '../src/components/conversation/find'
import { todoChangeText, todoState, type TodoChange } from '../src/components/conversation/todos'
import { md } from '../src/markdown'
import { sessionsState } from '../src/sessions'
import { answer, lastSocket, open, sessionOf, settle, state, unfold, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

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

const MAIL = { from: { session: 'S2', title: 't', agent: 'a', machine: 'B' }, text: '' }

const reportOf = (report: Report, text: string): Mail => ({ ...MAIL, kind: 'report', report, text })
const REPORTED: Item = {
  type: 'user',
  text: 'Next?\n\n[File: /w/build.log]',
  notes: [
    reportOf({ state: 'done', background: 1, userSaid: ['Skip it'] }, 'All pass'),
    reportOf({ state: 'ended' }, ''),
  ],
}

const none = new Map<number, TodoChange>()
const at = (m: Match) => [m.index, m.segment, m.start, m.end, m.nth]

describe('searchable text', () => {
  it('searchable text follows decision 15', () => {
    expect(segmentsOf(u('hello there'), null)).toEqual(['hello there'])
    expect(segmentsOf(u('hello there', false), null)).toEqual(['hello there'])

    const named = 'Look\n\n[File: C:\\app\\a.log]\n[File: /srv/b.log]'
    expect(segmentsOf(u(named), null)).toEqual(['a.log', 'b.log', 'Look'])
    expect(findMatches([u(named)], none, 'app')).toEqual([])
    expect(segmentsOf({ ...u(named), mail: MAIL } as Item, null)).toEqual([named])

    expect(segmentsOf(a('Some **bold** [link](https://x.test) words.'), null)).toEqual([
      'Some bold link words.\n',
    ])
    const byLead = (title: string, label: string) =>
      segmentsOf({ ...req(title, label), by: 'lead' } as Item, null)
    expect(byLead('git push', 'Lead allowed')).toEqual(['Lead allowed: git push'])
    expect(byLead('Colour?', 'Lead answered: Blue')).toEqual(['Lead answered: Blue', 'Colour?'])
    const stopping = { kind: 'team', target: 'stop_worker', input: '{"worker":"S7"}' }
    expect(segmentsOf(tool(stopping), null)).toEqual(['S7'])
    expect(segmentsOf(REPORTED, null)).toEqual([
      'Done · 1 background task running',
      'You told it: Skip it',
      'All pass',
      'Ended',
      'build.log',
      'Next?',
    ])

    const code = segmentsOf(a('Look:\n\n```rust\nfn main() {}\n```\n'), null)
    expect(code).toHaveLength(1)
    expect(code[0]).toContain('fn main() {}')
    expect(code[0]).not.toContain('rust')
    expect(code[0]).not.toContain('Copy code')

    const long = 'x'.repeat(200)
    expect(segmentsOf(tool({ target: long }), null)).toEqual([long])
    const shown = segmentsOf(tool(), null)
    expect(shown).toEqual(['cargo test'])
    for (const hidden of ['Run', 'Failed', 'failed output', 'command', 'old', 'new', '+1']) {
      expect(shown.join('|')).not.toContain(hidden)
    }
    expect(segmentsOf(tool({ target: null }), null)).toEqual([])
    expect(segmentsOf(tool({ kind: null }), null)).toEqual(['Run cargo test'])
    expect(segmentsOf(tool({ kind: undefined }), null)).toEqual(['Run cargo test'])

    const change: TodoChange = { type: 'one', verb: 'added', text: 'Write tests' }
    const todos = tool({ kind: 'todos', target: null, ok: true, diff: null })
    expect(segmentsOf(todos, change)).toEqual([todoChangeText(change)])
    expect(segmentsOf(todos, null)).toEqual([])

    expect(segmentsOf(req('Allow?', 'Allow once'), null)).toEqual(['Allow?', 'Allow once'])
    expect(segmentsOf(req('Allow?', null), null)).toEqual([])
    expect(segmentsOf(n('Failed: out of memory'), null)).toEqual(['Failed: out of memory'])
  })

  it('a message of the Hub is searched by the words shown for it', () => {
    const hub = { event: 'updated', version: '0.22.0', schedules: true, unanswered: false }
    const mail = { ...MAIL, kind: 'hub' as const, hub }
    const item: Item = { type: 'user', text: '', mail }
    expect(findMatches([item], none, 'updated to').map(at)).toEqual([[0, 0, 16, 26, 0]])
  })

  it('compaction is not searched', () => {
    expect(segmentsOf({ type: 'compaction', trigger: 'manual' }, null)).toEqual([])
    expect(segmentsOf({ type: 'compaction', trigger: 'auto', state: 'pending' }, null)).toEqual([])
    expect(segmentsOf(u('/compact keep the API design'), null)).toEqual([
      '/compact keep the API design',
    ])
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

    expect(findMatches([req('ab', 'cd')], none, 'bc')).toEqual([])
    expect(findMatches([u('ab'), u('cd')], none, 'bc')).toEqual([])

    const items = [u('x'), req('one ONE', 'one'), n('xone'), u('none'), a('One')]
    expect(findMatches(items, none, 'one').map(at)).toEqual([
      [1, 0, 0, 3, 0],
      [1, 0, 4, 7, 1],
      [1, 1, 0, 3, 2],
      [2, 0, 1, 4, 0],
      [3, 0, 1, 4, 0],
      [4, 0, 0, 3, 0],
    ])

    // Lower-casing `İ` changes its length.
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

    const other = a('other')
    segmentsOf(other, null)
    expect(render).toHaveBeenCalledTimes(2)
    item.text = 'one **two** three'
    expect(findMatches([item, other], none, 'three').map(at)).toEqual([[0, 0, 8, 13, 0]])
    expect(render).toHaveBeenCalledTimes(3)

    segmentsOf(a('one **two** three'), null)
    expect(render).toHaveBeenCalledTimes(4)
  })
})

describe('the current match', () => {
  it('the current match stays put', () => {
    const items: Item[] = [u('x'), u('x'), u('x'), u('x'), u('x'), u('find find'), u('find')]
    const first = findMatches(items, none, 'find')
    const current = first[1]!
    expect([current.index, current.nth]).toEqual([5, 1])

    const more: Item[] = [u('find'), ...items, u('find again')]
    const shifted = findMatches(more, none, 'find')
    const shiftedKey = { index: 6, nth: 1 }
    expect(keepCurrent(shiftedKey, shifted)).toBe(shifted[2])

    const appended = findMatches([...items, u('find')], none, 'find')
    const kept = keepCurrent(current, appended)
    expect(kept && [kept.index, kept.nth]).toEqual([5, 1])
    expect(appended.indexOf(kept!)).toBe(1)

    const fewer = [...items]
    fewer[5] = u('find only once')
    const after = keepCurrent(current, findMatches(fewer, none, 'find'))
    expect(after && [after.index, after.nth]).toEqual([6, 0])
    const last = findMatches([u('find'), u('x')], none, 'find')
    const wrapped = keepCurrent({ index: 1, nth: 0 }, last)
    expect(wrapped && [wrapped.index, wrapped.nth]).toEqual([0, 0])
    expect(keepCurrent(current, [])).toBeNull()
  })
})

const agent = {
  id: 'A1',
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}

async function openS1(items: Item[], over: Record<string, unknown> = {}, session: Partial<Session> = {}) {
  const s = sessionOf('S1', { state: 'running', ...session })
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', { status: 200, body: { sessions: [s], seq: 0, run: 'R' } })
  answer('GET /api/sessions/S1/items', {
    status: 200,
    body: {
      items,
      unavailable: false,
      session: s,
      pending: [],
      queued: [],
      turnRunning: true,
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
      ...over,
    },
  })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

const todoWrite = (...names: string[]): Item =>
  tool({
    title: 'TodoWrite',
    ok: true,
    kind: 'todos',
    target: null,
    input: '{}',
    output: null,
    diff: null,
    todos: { op: 'replace', items: names.map((text) => ({ id: null, text, status: 'pending' })) },
  })

const everything: Item[] = [
  u('Fix the build\n\n[File: /w/app.log]'),
  u('and this one never went out', false),
  a('Look at **this** [page](https://x.test):\n\n```rust\nfn main() {}\n```\n\nThen go.'),
  tool({ ok: true, kind: 'edit', target: 'src/main.rs', output: null, diff: { path: 'src/main.rs', oldText: 'a\n', newText: 'b\n' } }),
  tool({ target: 'cargo test --all' }),
  tool({ kind: null, title: 'Legacy tool' }),
  todoWrite('Write tests', 'Ship it'),
  req('Allow cargo?', 'Allow once'),
  req('Allow rm?', null),
  n('The agent failed: out of memory'),
  a('All done.'),
  REPORTED,
  { type: 'user', text: 'Bye', mail: reportOf({ state: 'done' }, 'Bye') },
  { type: 'request', kind: 'permission', title: 'git push', label: 'Lead allowed', by: 'lead' },
  { type: 'request', kind: 'question', title: 'Colour?', label: 'Lead answered: Blue', by: 'lead' },
  tool({ ok: true, kind: 'team', target: 'stop_worker', input: '{"worker":"S1"}' }),
  tool({ ok: true, kind: 'team', target: 'list_agents', input: '{}' }),
  u('Second turn'),
  tool({ ok: true, target: 'ls' }),
  tool({ ok: null, target: 'sleep 5' }),
]

describe('on the page', () => {
  it('data-find marks what is searched', async () => {
    await openS1(everything, { queued: [{ queueId: 'q1', text: 'queued words' }] })
    await unfold()
    const page = wrapper.element as HTMLElement

    for (const name of [
      'item-text',
      'tool-target',
      'todo-change',
      'request-title',
      'request-label',
      'notice',
    ]) {
      const found = [...page.querySelectorAll(`[data-test=${name}]`)]
      expect(found.length, name).toBeGreaterThan(0)
      for (const el of found) {
        if (el.closest('[data-item=queued]')) continue
        if (el.closest('[data-index="8"]')) {
          expect(el.hasAttribute('data-find'), name).toBe(false)
          continue
        }
        if (el.closest('[data-item=assistant]')) {
          expect(el.querySelector('.md')?.hasAttribute('data-find'), name).toBe(true)
        } else {
          expect(el.hasAttribute('data-find'), name).toBe(true)
        }
      }
    }
    const legacy = page.querySelector('[data-index="5"] [data-test=tool-title] > span')!
    expect(legacy.textContent).toBe('Legacy tool')
    expect(legacy.hasAttribute('data-find')).toBe(true)

    for (const name of [
      'not-sent',
      'request-cancelled',
      'tool-diffstat',
      'tool-status',
      'tool-body',
      'group-summary',
      'group-current',
      'changed-files',
      'task-dock',
    ]) {
      const found = [...page.querySelectorAll(`[data-test=${name}]`)]
      expect(found.length, name).toBeGreaterThan(0)
      for (const el of found) {
        expect(el.matches('[data-find]') || el.querySelector('[data-find]') !== null, name).toBe(false)
      }
    }
    expect(page.querySelector('[data-item=queued] [data-find]')).toBeNull()
    for (const target of page.querySelectorAll('[data-test=tool-target]')) {
      expect(target.previousElementSibling?.hasAttribute('data-find')).toBe(false)
    }

    const changes = todoState(everything).changes
    const shown = [...page.querySelectorAll<HTMLElement>('[data-test=item][data-index]')]
    expect(shown).toHaveLength(everything.length)
    for (const li of shown) {
      const index = Number(li.dataset.index)
      const texts = segmentElements(li).map((el) =>
        segmentTextNodes(el)
          .map((t) => t.data)
          .join(''),
      )
      expect(texts, `item ${index}`).toEqual(segmentsOf(everything[index]!, changes.get(index) ?? null))
    }
  })
})

describe('thinking', () => {
  it('thinking is not searched', async () => {
    const thinking: Item = { type: 'thinking', text: 'zebra', messageId: 'm1' }
    expect(segmentsOf(thinking, null)).toEqual([])

    await openS1([u('Go'), thinking])
    const row = wrapper.find('[data-index="1"]')
    const toggle = row.find('[data-test=thinking-toggle]')
    expect(toggle.exists()).toBe(true)
    expect(row.element.querySelector('[data-find]')).toBeNull()
    expect(segmentElements(row.element as HTMLElement)).toEqual([])
    await toggle.trigger('click')
    expect(row.find('[data-test=thinking-text]').text()).toBe('zebra')
    expect(row.element.querySelector('[data-find]')).toBeNull()
    expect(segmentElements(row.element as HTMLElement)).toEqual([])
  })
})
