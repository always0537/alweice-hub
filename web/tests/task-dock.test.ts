// The agent's to-do list on screen (PRD-11): the conversation's to-do state, worked out once and
// provided to its parts; each to-do call's line saying what it changed; and the Tasks card above
// the composer.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import type { Item, Session, TodoStatus, ToolItem, ToolTodos } from '../src/api'
import ToolCard from '../src/components/conversation/ToolCard.vue'
import { sessionsState } from '../src/sessions'
import {
  answer,
  lastSocket,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const mounted: VueWrapper[] = []
afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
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

/** What `GET /api/sessions/S1/items` answers. */
const viewOf = (over: Record<string, unknown> = {}, session: Partial<Session> = {}) => ({
  items: [],
  unavailable: false,
  session: sessionOf('S1', { state: 'running', ...session }),
  pending: [],
  queued: [],
  turnRunning: false,
  seq: 5,
  model: null,
  mode: null,
  models: [],
  modes: [],
  ...over,
})

/** Signed in with S1 (running unless `session` says otherwise) open, the events connected. */
async function openS1(view: unknown = viewOf(), session: Partial<Session> = { state: 'running' }) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', session)], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', { status: 200, body: view })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

/** An event of S1. */
const ev = (seq: number, type: string, data: unknown = {}) => ({
  machine: 'local',
  seq,
  type: `session.${type}`,
  session: 'S1',
  data,
})

async function send(...events: unknown[]) {
  for (const e of events) lastSocket().serverSend(e)
  await settle()
}

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const allByTest = (name: string) => wrapper.findAll(`[data-test=${name}]`)

/** Opens every folded turn, then every folded group of tool calls. */
async function unfold() {
  for (const name of ['turn-summary', 'group-summary']) {
    for (const row of allByTest(name)) {
      if (row.attributes('aria-expanded') === 'false') await row.trigger('click')
    }
  }
}

const u = (text = 'plan it'): Item => ({ type: 'user', text })

/** A to-do call with a result. */
const todo = (todos: ToolTodos | null, over: Partial<ToolItem> = {}): ToolItem => ({
  type: 'tool',
  title: 'TodoWrite',
  ok: true,
  toolCallId: 't1',
  kind: 'todos',
  target: null,
  input: '{\n  "todos": []\n}',
  output: null,
  diff: null,
  todos,
  truncated: false,
  ...over,
})
/** A whole list written (TodoWrite). */
const write = (...entries: [string, TodoStatus][]) =>
  todo({ op: 'replace', items: entries.map(([text, status]) => ({ id: null, text, status })) })
/** A task added (TaskCreate). */
const add = (id: string, text: string) =>
  todo({ op: 'add', items: [{ id, text, status: 'pending' }] }, { title: 'TaskCreate' })
/** The list read (TaskList). */
const check = () => todo({ op: 'read', items: [] }, { title: 'TaskList' })

/** A whole list written (TodoWrite), as the call's and its result's events from `seq` on. */
function called(seq: number, id: string, ...entries: [string, TodoStatus][]) {
  const todos: ToolTodos = {
    op: 'replace',
    items: entries.map(([text, status]) => ({ id: null, text, status })),
  }
  return [
    ev(seq, 'tool_call', {
      toolCallId: id,
      title: 'TodoWrite',
      kind: 'todos',
      target: null,
      input: '{}',
      diff: null,
      todos,
      truncated: false,
    }),
    ev(seq + 1, 'tool_result', {
      toolCallId: id,
      ok: true,
      output: null,
      diff: null,
      title: null,
      kind: null,
      target: null,
      todos: null,
      truncated: false,
    }),
  ]
}

describe('to-do calls', () => {
  it('todo state is provided once', async () => {
    // On its own (nothing provided): no warning, the verb as before.
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const alone = mount(ToolCard, {
      props: { tool: write(['A', 'pending']), live: true, index: 1 },
      attachTo: document.body,
    })
    mounted.push(alone)
    expect(alone.get('[data-test=tool-title]').text()).toBe('Check to-dos')
    expect(alone.find('[data-test=todo-change]').exists()).toBe(false)
    expect(warn).not.toHaveBeenCalled()
    warn.mockRestore()

    // In a conversation the same card says what it changed.
    await openS1(viewOf({ items: [u(), write(['A', 'pending'])] }))
    await unfold()
    const card = byTest('tool')
    expect(card.get('[data-test=todo-change]').text()).toBe('Created 1 task')
    expect(card.text()).not.toContain('Check to-dos')
  })

  it('todo calls show what changed', async () => {
    const items = [
      u(),
      write(['A', 'pending'], ['B', 'pending']),
      write(['A', 'in_progress'], ['B', 'pending']),
      check(),
    ]
    await openS1(viewOf({ items }))
    // The turn ended: folded, and the three calls are its only group, so opening the turn shows
    // the cards at once.
    expect(byTest('tool').exists()).toBe(false)
    await byTest('turn-summary').trigger('click')
    const cards = allByTest('tool')
    expect(cards).toHaveLength(3)
    expect(cards.map((c) => c.get('[data-test=todo-change]').text())).toEqual([
      'Created 2 tasks',
      'Started: A',
      'Checked tasks',
    ])
    expect(wrapper.text()).not.toContain('Check to-dos')
    // Opening one shows its input as before.
    await cards[0]!.get('button').trigger('click')
    expect(cards[0]!.get('[data-test=tool-body]').text()).toContain('"todos": []')
  })

  it('failed and old todo calls look as before', async () => {
    const items = [
      u(),
      { ...write(['A', 'pending']), ok: false, output: 'no such tool' },
      { ...write(['A', 'pending']), ok: null },
      { ...write(['A', 'pending']), todos: null },
    ]
    await openS1(viewOf({ items }))
    await unfold()
    const cards = allByTest('tool')
    expect(cards).toHaveLength(3)
    expect(wrapper.find('[data-test=todo-change]').exists()).toBe(false)
    for (const c of cards) expect(c.get('[data-test=tool-title]').text()).toBe('Check to-dos')
    const [failed, running, old] = [cards[0]!, cards[1]!, cards[2]!]
    expect(failed.attributes('data-state')).toBe('failed')
    expect(failed.get('[data-test=tool-status]').text()).toBe('Failed')
    expect(failed.get('[data-test=tool-body]').text()).toContain('no such tool')
    expect(running.attributes('data-state')).toBe('running')
    expect(old.attributes('data-state')).toBe('done')
    await old.get('button').trigger('click')
    expect(old.get('[data-test=tool-body]').text()).toContain('"todos": []')
  })
})

describe('the Tasks card', () => {
  const dock = () => byTest('task-dock')

  it('the dock shows while tasks are open', async () => {
    await openS1(viewOf({ items: [u(), write(['A', 'completed'], ['B', 'pending'])] }))
    // Above the composer, one only.
    expect(allByTest('task-dock')).toHaveLength(1)
    const composer = byTest('chat').element
    expect(dock().element.nextElementSibling).toBe(composer)
    // All completed: gone.
    await send(...called(6, 't2', ['A', 'completed'], ['B', 'completed']))
    expect(dock().exists()).toBe(false)
    // Open again: back.
    await send(...called(8, 't3', ['A', 'completed'], ['B', 'pending']))
    expect(allByTest('task-dock')).toHaveLength(1)
  })

  it('the dock is not there without tasks', async () => {
    await openS1(viewOf({ items: [u(), { type: 'assistant', text: 'hi' }] }))
    expect(byTest('chat').exists()).toBe(true)
    expect(dock().exists()).toBe(false)
  })

  it('the dock is not there once the conversation ended', async () => {
    const items = [u(), write(['A', 'pending'])]
    await openS1(viewOf({ items }, { state: 'ended' }), { state: 'ended' })
    expect(byTest('ended').exists()).toBe(true)
    expect(dock().exists()).toBe(false)
  })

  it('the dock goes as the conversation ends', async () => {
    await openS1(viewOf({ items: [u(), write(['A', 'pending'])] }))
    expect(dock().exists()).toBe(true)
    await send(ev(6, 'updated', sessionOf('S1', { state: 'ended' })))
    expect(byTest('ended').exists()).toBe(true)
    expect(dock().exists()).toBe(false)
  })

  it('the dock starts closed in another session', async () => {
    const items = [u(), write(['A', 'pending'])]
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
    answer('GET /api/sessions', {
      status: 200,
      body: {
        sessions: [sessionOf('S1', { state: 'running' }), sessionOf('S2', { state: 'running' })],
        seq: 0,
        run: 'R',
      },
    })
    answer('GET /api/sessions/S1/items', { status: 200, body: viewOf({ items }) })
    const s2 = { ...viewOf({ items }), session: sessionOf('S2', { state: 'running' }) }
    answer('GET /api/sessions/S2/items', { status: 200, body: s2 })
    await open('/sessions/S1')
    lastSocket().serverOpen()
    lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    await settle()
    await byTest('task-dock-toggle').trigger('click')
    expect(byTest('task-item').exists()).toBe(true)
    await router.push('/sessions/S2')
    await settle()
    expect(byTest('task-dock-title').text()).toBe('Tasks 0/1')
    expect(byTest('task-dock-toggle').attributes('aria-expanded')).toBe('false')
    expect(byTest('task-item').exists()).toBe(false)
  })

  it('the dock lists the tasks', async () => {
    await openS1(
      viewOf({ items: [u(), write(['A', 'completed'], ['B', 'in_progress'], ['C', 'pending'])] }),
    )
    expect(byTest('task-dock-title').text()).toBe('Tasks 1/3')
    expect(byTest('task-item').exists()).toBe(false)
    const toggle = () => byTest('task-dock-toggle')
    expect(toggle().attributes('aria-label')).toBe('Show tasks')
    expect(toggle().attributes('data-tip')).toBe('Show tasks')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    await toggle().trigger('click')
    const tasks = allByTest('task-item')
    expect(tasks.map((t) => t.text())).toEqual(['A', 'B', 'C'])
    expect(tasks.map((t) => t.attributes('data-status'))).toEqual([
      'completed',
      'in_progress',
      'pending',
    ])
    expect(tasks.map((t) => t.classes().includes('line-through'))).toEqual([true, false, false])
    expect(toggle().attributes('aria-label')).toBe('Hide tasks')
    expect(toggle().attributes('data-tip')).toBe('Hide tasks')
    expect(toggle().attributes('aria-expanded')).toBe('true')
    await toggle().trigger('click')
    expect(byTest('task-item').exists()).toBe(false)
  })

  it('the dock updates in place', async () => {
    await openS1(
      viewOf({ items: [u(), write(['A', 'completed'], ['B', 'in_progress'], ['C', 'pending'])] }),
    )
    await byTest('task-dock-toggle').trigger('click')
    const before = dock().element
    await send(...called(6, 't2', ['A', 'completed'], ['B', 'completed'], ['C', 'pending']))
    expect(dock().element).toBe(before)
    expect(byTest('task-dock-title').text()).toBe('Tasks 2/3')
    expect(byTest('task-dock-toggle').attributes('aria-expanded')).toBe('true')
    const tasks = allByTest('task-item')
    expect(tasks.map((t) => t.classes().includes('line-through'))).toEqual([true, true, false])
  })

  it('the dock shows the latest list', async () => {
    await openS1(viewOf({ items: [u(), write(['A', 'pending'], ['B', 'pending']), add('1', 'X')] }))
    expect(byTest('task-dock-title').text()).toBe('Tasks 0/1')
    await byTest('task-dock-toggle').trigger('click')
    expect(allByTest('task-item').map((t) => t.text())).toEqual(['X'])
    await send(...called(6, 't2', ['A', 'completed'], ['B', 'pending']))
    expect(byTest('task-dock-title').text()).toBe('Tasks 1/2')
    expect(allByTest('task-item').map((t) => t.text())).toEqual(['A', 'B'])
  })

})
