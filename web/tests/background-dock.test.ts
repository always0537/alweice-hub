// The background card above the composer (PRD-20): when it shows and where, its title, its rows
// (name, kind, elapsed time, Stop), the elapsed time counting only while open, and Stop with its
// answers.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import type { BackgroundItem, Item, Session, TodoStatus, ToolItem } from '../src/api'
import BackgroundDock from '../src/components/conversation/BackgroundDock.vue'
import { STOP_WAIT_MS } from '../src/components/conversation/stop'
import { sessionsState } from '../src/sessions'
import {
  answer,
  calls,
  error,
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

afterEach(() => {
  vi.useRealTimers()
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

/** What `GET /api/sessions/<id>/items` answers. */
const viewOf = (over: Record<string, unknown> = {}, session: Partial<Session> = {}, id = 'S1') => ({
  items: [],
  unavailable: false,
  session: sessionOf(id, { state: 'running', ...session }),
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

/** Signed in with the sessions on the list, `/sessions/S1` open, the events connected. */
async function openWith(sessions: Session[], views: Record<string, unknown>) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const [id, view] of Object.entries(views)) {
    answer(`GET /api/sessions/${id}/items`, { status: 200, body: view })
  }
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

/** S1 open, running unless `session` says otherwise, with this background work. */
async function openS1(background: BackgroundItem[], session: Partial<Session> = {}, over = {}) {
  const s: Partial<Session> = { state: 'running', background, ...session }
  await openWith([sessionOf('S1', s)], { S1: viewOf(over, s) })
}

let seq = 6
/** S1's state as the core sends it, with this background work. */
async function backgroundNow(items: BackgroundItem[]) {
  lastSocket().serverSend({
    machine: 'local',
    seq: seq++,
    type: 'session.state',
    session: 'S1',
    data: { state: 'running', turnRunning: false, models: [], modes: [], background: items },
  })
  await settle()
}

const item = (id: string, over: Partial<BackgroundItem> = {}): BackgroundItem => ({
  id,
  kind: 'subagent',
  description: `work ${id}`,
  startedAt: null,
  stoppable: true,
  ...over,
})

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const allByTest = (name: string) => wrapper.findAll(`[data-test=${name}]`)
const dock = () => byTest('background-dock')
const toggle = () => byTest('background-dock-toggle')
const rows = () => allByTest('background-item')
const rowOf = (id: string) => rows()[rows().findIndex((r) => r.text().includes(`work ${id}`))]!
const stopOf = (id: string) => rowOf(id).find('[data-test=background-stop]')
const stops = (id: string) =>
  calls.filter((c) => c.path === `/api/sessions/S1/background/${id}/stop`)

async function openCard() {
  if (toggle().attributes('aria-expanded') === 'false') await toggle().trigger('click')
}

/** A whole to-do list written, with a result. */
const todoList = (...entries: [string, TodoStatus][]): ToolItem => ({
  type: 'tool',
  title: 'TodoWrite',
  ok: true,
  toolCallId: 't1',
  kind: 'todos',
  target: null,
  input: '{}',
  output: null,
  diff: null,
  todos: { op: 'replace', items: entries.map(([text, status]) => ({ id: null, text, status })) },
  truncated: false,
})
const u: Item = { type: 'user', text: 'go' }

describe('the background card', () => {
  it('it shows only while there is background work', async () => {
    await openS1([])
    expect(byTest('chat').exists()).toBe(true)
    expect(dock().exists()).toBe(false)
    await backgroundNow([item('a1')])
    expect(dock().exists()).toBe(true)
    await backgroundNow([])
    expect(dock().exists()).toBe(false)
  })

  it('it sits above the Tasks card and the composer', async () => {
    await openS1([item('a1')], {}, { items: [u, todoList(['A', 'pending'])] })
    const tasks = byTest('task-dock')
    expect(dock().element.nextElementSibling).toBe(tasks.element)
    expect(tasks.element.nextElementSibling).toBe(byTest('chat').element)
  })

  it('without tasks it sits right above the composer', async () => {
    await openS1([item('a1')])
    expect(byTest('task-dock').exists()).toBe(false)
    expect(dock().element.nextElementSibling).toBe(byTest('chat').element)
  })

  it('it is not there once the conversation ended', async () => {
    await openS1([item('a1')], { state: 'ended' })
    expect(byTest('ended').exists()).toBe(true)
    expect(dock().exists()).toBe(false)
  })

  it('it starts closed in another session and back', async () => {
    const s1 = sessionOf('S1', { state: 'running', background: [item('a1')] })
    const s2 = sessionOf('S2', { state: 'running', background: [item('b1')] })
    await openWith([s1, s2], {
      S1: viewOf({}, s1),
      S2: viewOf({}, s2, 'S2'),
    })
    await openCard()
    expect(toggle().attributes('aria-expanded')).toBe('true')
    await router.push('/sessions/S2')
    await settle()
    expect(toggle().attributes('aria-expanded')).toBe('false')
    await router.push('/sessions/S1')
    await settle()
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(rows()).toHaveLength(0)
  })

  it('closed, its title is the count by kind', async () => {
    await openS1([
      item('a1'),
      item('a2'),
      item('a3'),
      item('b1', { kind: 'shell', description: 'sleep 120' }),
    ])
    expect(byTest('background-dock-title').text()).toBe('3 subagents · 1 shell')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(toggle().attributes('aria-label')).toBe('Show background tasks')
    expect(toggle().attributes('data-tip')).toBe('Show background tasks')
    expect(rows()).toHaveLength(0)
    await openCard()
    expect(toggle().attributes('aria-expanded')).toBe('true')
    expect(toggle().attributes('aria-label')).toBe('Hide background tasks')
    expect(toggle().attributes('data-tip')).toBe('Hide background tasks')
    expect(rows()).toHaveLength(4)
  })

  it('open, a row for each piece of work', async () => {
    const at = Date.now()
    const listed: BackgroundItem[] = [
      item('a1', { description: 'first\nsecond line', startedAt: at }),
      item('b1', { kind: 'shell', description: '', startedAt: null, stoppable: false }),
      item('m1', { kind: 'monitor', description: '  \n ', startedAt: at }),
      { id: 'c1', kind: 'scheduled', description: 'tick', startedAt: null },
      item('d1', { description: '<b>x</b>' }),
    ]
    await openS1(listed)
    await openCard()
    const names = allByTest('background-name')
    expect(names.map((n) => n.text())).toEqual(['first\nsecond line', 'shell', 'monitor', 'tick', '<b>x</b>'])
    expect(names.map((n) => n.attributes('data-tip'))).toEqual([
      'first\nsecond line',
      'shell',
      'monitor',
      'tick',
      '<b>x</b>',
    ])
    expect(names[4]!.find('b').exists()).toBe(false)
    expect(allByTest('background-kind').map((k) => k.text())).toEqual([
      'subagent',
      'shell',
      'monitor',
      'scheduled',
      'subagent',
    ])
    const has = (i: number, test: string) => rows()[i]!.find(`[data-test=${test}]`).exists()
    expect([0, 1, 2, 3, 4].map((i) => has(i, 'background-elapsed'))).toEqual([
      true,
      false,
      true,
      false,
      false,
    ])
    // Stop only where the agent can stop it; missing counts as no.
    expect([0, 1, 2, 3, 4].map((i) => has(i, 'background-stop'))).toEqual([
      true,
      false,
      true,
      false,
      true,
    ])
    expect(rows()[0]!.get('[data-test=background-stop]').text()).toBe('Stop')
  })

  it('the elapsed time counts while open', async () => {
    await openS1([])
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] })
    vi.setSystemTime(2_000_000_000_000)
    await backgroundNow([
      item('a1', { startedAt: Date.now() - 45_000 }),
      item('a2', { startedAt: Date.now() + 500_000 }),
    ])
    // Closed: no clock running.
    expect(vi.getTimerCount()).toBe(0)
    await openCard()
    const elapsed = () => allByTest('background-elapsed').map((e) => e.text())
    expect(elapsed()).toEqual(['45s', '0s'])
    await vi.advanceTimersByTimeAsync(2000)
    expect(elapsed()).toEqual(['47s', '0s'])
    // Closed again: the clock stops; opened, the time is the current one at once.
    await toggle().trigger('click')
    expect(vi.getTimerCount()).toBe(0)
    vi.setSystemTime(Date.now() + 60_000)
    await openCard()
    expect(elapsed()).toEqual(['1m', '0s'])
  })

  describe('Stop', () => {
    it('stopped: Stopping until the row goes', async () => {
      answer('POST /api/sessions/S1/background/a1/stop', { status: 202, body: {} })
      await openS1([item('a1'), item('a2')])
      vi.useFakeTimers()
      await openCard()
      await stopOf('a1').trigger('click')
      expect(stopOf('a1').text()).toBe('Stopping…')
      expect(stopOf('a1').attributes('aria-label')).toBe('Stopping…')
      expect(stopOf('a1').attributes('disabled')).toBeDefined()
      expect(stopOf('a2').text()).toBe('Stop')
      await vi.advanceTimersByTimeAsync(0)
      expect(stops('a1')).toHaveLength(1)
      expect(stops('a1')[0]!.method).toBe('POST')
      expect(JSON.parse(stops('a1')[0]!.body!)).toEqual({})
      // Taken: still Stopping until the list says it went.
      expect(stopOf('a1').text()).toBe('Stopping…')
      await backgroundNow([item('a2')])
      expect(rows()).toHaveLength(1)
      expect(allByTest('background-name').map((n) => n.text())).toEqual(['work a2'])
      expect(stopOf('a2').text()).toBe('Stop')
    })

    it('stopped but still listed: Stop again after the wait', async () => {
      answer('POST /api/sessions/S1/background/a1/stop', { status: 202, body: {} })
      await openS1([item('a1')])
      vi.useFakeTimers()
      await openCard()
      await stopOf('a1').trigger('click')
      await vi.advanceTimersByTimeAsync(9_999)
      expect(stopOf('a1').text()).toBe('Stopping…')
      await vi.advanceTimersByTimeAsync(1)
      expect(stopOf('a1').text()).toBe('Stop')
      expect(stopOf('a1').attributes('disabled')).toBeUndefined()
      expect(byTest('background-stop-error').exists()).toBe(false)
    })

    it('refused: Stop at once and why under the row', async () => {
      answer(
        'POST /api/sessions/S1/background/a1/stop',
        error(424, 'AGENT_ERROR', 'busy'),
        'pending',
      )
      await openS1([item('a1'), item('a2')])
      await openCard()
      await stopOf('a1').trigger('click')
      await settle()
      expect(stopOf('a1').text()).toBe('Stop')
      expect(stopOf('a1').attributes('disabled')).toBeUndefined()
      const why = rowOf('a1').get('[data-test=background-stop-error]')
      expect(why.text()).toBe("Couldn't stop: busy")
      expect(why.attributes('role')).toBe('alert')
      expect(allByTest('background-stop-error')).toHaveLength(1)
      expect(rowOf('a2').find('[data-test=background-stop-error]').exists()).toBe(false)
      // Pressed again: the line goes first.
      await stopOf('a1').trigger('click')
      expect(byTest('background-stop-error').exists()).toBe(false)
      expect(stopOf('a1').text()).toBe('Stopping…')
    })

    it('not reached: Stopping until the wait, no line', async () => {
      // The app shows "Can't reach" over everything: the card alone, to see what it does.
      answer('POST /api/sessions/S1/background/a1/stop', { status: 500 })
      vi.useFakeTimers()
      const card = mount(BackgroundDock, {
        props: { sessionId: 'S1', items: [item('a1')] },
        attachTo: document.body,
      })
      await card.get('[data-test=background-dock-toggle]').trigger('click')
      const stop = () => card.get('[data-test=background-stop]')
      await stop().trigger('click')
      await vi.advanceTimersByTimeAsync(0)
      expect(stops('a1')).toHaveLength(1)
      expect(stop().text()).toBe('Stopping…')
      expect(card.find('[data-test=background-stop-error]').exists()).toBe(false)
      await vi.advanceTimersByTimeAsync(STOP_WAIT_MS - 1)
      expect(stop().text()).toBe('Stopping…')
      await vi.advanceTimersByTimeAsync(1)
      expect(stop().text()).toBe('Stop')
      expect(card.find('[data-test=background-stop-error]').exists()).toBe(false)
      card.unmount()
    })

    it('pressed twice: sent once; a row that comes back starts afresh', async () => {
      answer(
        'POST /api/sessions/S1/background/a1/stop',
        'pending',
        error(424, 'AGENT_ERROR', 'busy'),
      )
      await openS1([item('a1'), item('a2')])
      await openCard()
      await stopOf('a1').trigger('click')
      await stopOf('a1').trigger('click')
      await settle()
      expect(stops('a1')).toHaveLength(1)

      // Refused, then gone and back with the same id: no line, Stop.
      await backgroundNow([item('a2')])
      await backgroundNow([item('a1'), item('a2')])
      expect(stopOf('a1').text()).toBe('Stop')
      await stopOf('a1').trigger('click')
      await settle()
      expect(rowOf('a1').get('[data-test=background-stop-error]').text()).toBe(
        "Couldn't stop: busy",
      )
      await backgroundNow([item('a2')])
      await backgroundNow([item('a1'), item('a2')])
      expect(byTest('background-stop-error').exists()).toBe(false)
      expect(stopOf('a1').text()).toBe('Stop')
    })
  })
})
