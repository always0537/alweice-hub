// The conversation area as in V1 (PRD-07): no header, the composer with one Send or Stop button,
// the chips, and what shows while the conversation is read, empty or answered.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Session } from '../src/api'
import { sessionsState } from '../src/sessions'
import { ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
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
  answer(
    'GET /api/sessions/S1/items',
    view === 'pending' ? 'pending' : typeof view === 'object' && view !== null && 'later' in view
      ? (view as never)
      : { status: 200, body: view },
  )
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

describe('the conversation area', () => {
  it('no header, only a narrow bar', async () => {
    await openS1()
    for (const gone of ['session-header', 'session-heading', 'remove-session']) {
      expect(byTest(gone).exists()).toBe(false)
    }
    // The app's own list button is not there too: the bar has it.
    expect(wrapper.findAll('[data-test=open-list]')).toHaveLength(1)
    const bar = byTest('narrow-bar')
    expect(bar.classes()).toContain('md:hidden')
    expect(bar.find('[data-test=narrow-title]').text()).toBe('Title S1')
    const openList = bar.find('[data-test=open-list]')
    expect(openList.attributes('aria-label')).toBe('Open conversation list')
    await openList.trigger('click')
    expect(ui.drawer).toBe(true)

    // The status mark follows the list (I2), the title too; an empty title is New conversation.
    const mark = () => bar.find('[role=img]').attributes('aria-label')
    expect(mark()).toBe('Idle')
    const updated = (over: Partial<Session>) => ev(6, 'updated', sessionOf('S1', over))
    await send({ ...updated({ state: 'running', turnRunning: true, title: '' }), seq: 6 })
    expect(mark()).toBe('Working')
    expect(bar.find('[data-test=narrow-title]').text()).toBe('New conversation')
    await send({ ...updated({ state: 'waiting' }), seq: 7 })
    expect(mark()).toBe('Needs you')
    await send({ ...updated({ state: 'ended' }), seq: 8 })
    expect(mark()).toBe('Ended')
  })

  it('composer sends, queues and stops in one place', async () => {
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p1' } })
    const ok = { status: 202, body: {} }
    answer('POST /api/sessions/S1/interrupt', ok, error(502, 'AGENT_ERROR', 'busy'))
    await openS1(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    const input = () => byTest('chat-input')
    const sendBtn = () => byTest('send')
    const stopBtn = () => byTest('stop')
    const posts = () => calls.filter((c) => c.path === '/api/sessions/S1/prompts')

    // No turn: Send only, disabled while empty.
    expect(input().attributes('placeholder')).toBe('Type a message')
    expect(byTest('chat-hint').text()).toBe('Enter to send, Shift + Enter for a new line')
    expect(sendBtn().attributes('aria-label')).toBe('Send')
    expect(stopBtn().exists()).toBe(false)
    expect(sendBtn().attributes('disabled')).toBeDefined()
    await input().setValue('   ')
    expect(sendBtn().attributes('disabled')).toBeDefined()
    await input().setValue('go')
    expect(sendBtn().attributes('disabled')).toBeUndefined()
    await input().setValue('')

    // A turn runs: Stop in the same place, and the busy hint.
    await send(ev(6, 'turn_started'))
    expect(sendBtn().exists()).toBe(false)
    expect(stopBtn().attributes('aria-label')).toBe('Stop')
    expect(input().attributes('placeholder')).toBe(
      'The agent is still working; a message sent now is queued',
    )
    // Shift+Enter is a new line; Enter sends, and the core queues it.
    await input().setValue('next')
    await input().trigger('keydown', { key: 'Enter', shiftKey: true })
    await settle()
    expect(posts()).toHaveLength(0)
    await input().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(posts()).toHaveLength(1)
    expect(JSON.parse(posts()[0]!.body!)).toEqual({ text: 'next' })
    await send(ev(7, 'prompt_queued', { queueId: 'p1', text: 'next' }))
    const last = wrapper.findAll('[data-test=item]').at(-1)!
    expect(last.attributes('data-item')).toBe('queued')
    expect(last.find('[data-test=queued]').text()).toBe('Queued')

    // Stop: Stopping…, then refused; 10 seconds without the turn ending: Stop again.
    vi.useFakeTimers()
    try {
      await stopBtn().trigger('click')
      await vi.advanceTimersByTimeAsync(0)
      expect(stopBtn().attributes('aria-label')).toBe('Stopping…')
      expect(stopBtn().attributes('disabled')).toBeDefined()
      expect(sendBtn().exists()).toBe(false)
      await vi.advanceTimersByTimeAsync(10_000)
      expect(stopBtn().attributes('aria-label')).toBe('Stop')
      await stopBtn().trigger('click')
      await vi.advanceTimersByTimeAsync(0)
      expect(byTest('stop-error').text()).toBe("Couldn't stop: busy")
      expect(stopBtn().attributes('disabled')).toBeUndefined()
    } finally {
      vi.useRealTimers()
    }

    // The turn ended: Send again, never both.
    await send(ev(8, 'turn_ended', { reason: 'done' }))
    expect(stopBtn().exists()).toBe(false)
    expect(sendBtn().exists()).toBe(true)
    expect(input().attributes('placeholder')).toBe('Type a message')
  })

  it('chips switch model and permission mode', async () => {
    const switched = later()
    answer('PUT /api/sessions/S1/model', switched.reply, error(502, 'AGENT_REJECTED', 'no'))
    answer('PUT /api/sessions/S1/mode', { status: 200, body: { mode: 'plan' } })
    await openS1(
      viewOf({
        models: [
          { id: 'm1', name: 'Small' },
          { id: 'm2', name: 'Big' },
        ],
        model: 'm1',
        modes: [
          { id: 'ask', name: 'Ask' },
          { id: 'plan', name: 'Plan' },
        ],
        mode: 'ask',
      }),
    )
    // Chips, named by hidden labels.
    const model = () => wrapper.find('#session-model')
    const mode = () => wrapper.find('#session-mode')
    expect(byTest('model-menu').find('#session-model').exists()).toBe(true)
    expect(byTest('mode-menu').find('#session-mode').exists()).toBe(true)
    expect(model().attributes('aria-labelledby')).toBe('session-model-label session-model')
    expect(wrapper.find('#session-model-label').text()).toBe('Model')
    expect(wrapper.find('#session-model-label').classes()).toContain('sr-only')
    expect(wrapper.find('#session-mode-label').text()).toBe('Permission mode')
    expect(model().text()).toBe('Small')
    expect(mode().text()).toBe('Ask')

    async function pick(menu: string, label: string) {
      await wrapper.find(menu).trigger('keydown', { key: 'ArrowDown' })
      await settle()
      const option = wrapper.findAll(`${menu}-list [role=option]`).find((o) => o.text() === label)!
      await option.trigger('mousedown')
      await settle()
    }

    // The new value once the agent switched.
    await pick('#session-model', 'Big')
    const puts = () => calls.filter((c) => c.path === '/api/sessions/S1/model')
    expect(puts()[0]!.method).toBe('PUT')
    expect(JSON.parse(puts()[0]!.body!)).toEqual({ model: 'm2' })
    expect(model().text()).toBe('Small')
    switched.give({ status: 200, body: { model: 'm2' } })
    await settle()
    expect(model().text()).toBe('Big')

    // Refused: the old value, and why.
    await pick('#session-model', 'Small')
    expect(model().text()).toBe('Big')
    expect(byTest('switch-error').text()).toBe("The agent didn't accept this setting: no")

    await pick('#session-mode', 'Plan')
    expect(mode().text()).toBe('Plan')

    // Empty or null lists: no chip.
    await send(ev(6, 'state', { state: 'running', models: null, model: null, modes: [], mode: null }))
    expect(byTest('model-menu').exists()).toBe(false)
    expect(byTest('mode-menu').exists()).toBe(false)
  })

  it('reading, empty and working', async () => {
    const items = later()
    await openS1(items.reply)
    expect(byTest('items-loading').text()).toBe('Reading the conversation from work…')
    items.give({ status: 200, body: viewOf() })
    await settle()
    expect(byTest('items-loading').exists()).toBe(false)
    expect(byTest('no-content').text()).toBe('This conversation has no content.')
    expect(byTest('working').exists()).toBe(false)

    // A turn: Working… at the end, read out politely; gone when it ends.
    await send(ev(6, 'turn_started'), ev(7, 'user_message', { text: 'hi' }))
    expect(byTest('no-content').exists()).toBe(false)
    const working = byTest('working')
    expect(working.text()).toBe('Working…')
    expect(working.attributes('aria-live')).toBe('polite')
    expect(working.find('.mark-working').exists()).toBe(true)
    await send(ev(8, 'turn_ended', { reason: 'done' }))
    expect(byTest('working').exists()).toBe(false)
  })
})

afterEach(() => {
  vi.useRealTimers()
})
