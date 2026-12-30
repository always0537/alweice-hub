// The conversation area as in V1 (PRD-07): no header, the composer with one Send or Stop button,
// the chips, and what shows while the conversation is read, empty or answered.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { DRAFT_SAVE_MS, DRAFT_STORAGE_KEY } from '../src/draft'
import { RECONNECT_MS } from '../src/events'
import type { Session } from '../src/api'
import { startResume } from '../src/resume'
import { session } from '../src/session'
import { sessionRoute, sessionsState } from '../src/sessions'
import { isScrolledUp } from '../src/components/conversation/scroll'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  setScreenWidth,
  setTouchPrimary,
  settle,
  state,
  unfold,
  useFakeCore,
  wrapper,
  LAUNCH,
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

async function resizeTo(px: number) {
  Object.defineProperty(window, 'innerWidth', { value: px, configurable: true })
  window.dispatchEvent(new Event('resize'))
  await nextTick()
}
afterEach(() => resizeTo(1024))

describe('the conversation area', () => {
  it('no header, only a narrow bar', async () => {
    await openS1()
    // The app's own list button is not there too: the bar has it.
    expect(wrapper.findAll('[data-test=open-list]')).toHaveLength(1)
    const bar = byTest('narrow-bar')
    expect(bar.isVisible()).toBe(false)
    expect(byTest('tab-bar').isVisible()).toBe(true)
    await resizeTo(375)
    expect(bar.isVisible()).toBe(true)
    expect(byTest('tab-bar').exists()).toBe(false)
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
    answer('POST /api/sessions/S1/interrupt', ok, error(424, 'AGENT_ERROR', 'busy'))
    await openS1(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    const input = () => byTest('chat-input')
    const sendBtn = () => byTest('send')
    const stopBtn = () => byTest('stop')
    const posts = () => calls.filter((c) => c.path === '/api/sessions/S1/prompts')

    // No turn: the placeholder and the hint.
    expect(input().attributes('placeholder')).toBe('Type a message')
    expect(byTest('chat-hint').text()).toBe('Enter to send, Shift + Enter for a new line')
    await input().setValue('')

    // A turn runs: Stop in the same place, and the busy hint.
    await send(ev(6, 'turn_started'))
    expect(sendBtn().exists()).toBe(false)
    expect(stopBtn().attributes('aria-label')).toBe('Stop')
    for (const name of ['placeholder', 'aria-label']) {
      expect(input().attributes(name)).toBe(
        'The agent is still working; it reads your message after this step',
      )
    }
    // Enter sends all the same.
    await input().setValue('next')
    await input().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(posts()).toHaveLength(1)
    expect(JSON.parse(posts()[0]!.body!)).toEqual({ text: 'next' })
    await send(ev(7, 'prompt_queued', { queueId: 'p1', text: 'next' }))
    const last = wrapper.findAll('[data-test=item]').at(-1)!
    expect(last.attributes('data-item')).toBe('queued')
    expect(last.find('[data-test=queued]').text()).toBe('Queued')

    // The turn ended: Send again, never both.
    await send(ev(8, 'turn_ended', { reason: 'done' }))
    expect(stopBtn().exists()).toBe(false)
    expect(sendBtn().exists()).toBe(true)
    expect(input().attributes('placeholder')).toBe('Type a message')
  })

  it('chips switch model and permission mode', async () => {
    const switched = later()
    answer('PUT /api/sessions/S1/model', switched.reply, error(424, 'AGENT_REJECTED', 'no'))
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
    const model = () => wrapper.find('[id$=session-model]')
    const mode = () => wrapper.find('[id$=session-mode]')
    expect(byTest('model-menu').find('[id$=session-model]').exists()).toBe(true)
    expect(byTest('mode-menu').find('[id$=session-mode]').exists()).toBe(true)
    expect(model().attributes('aria-labelledby')).toBe(
      `${wrapper.find('[id$=session-model-label]').attributes('id')} ${model().attributes('id')}`,
    )
    expect(wrapper.find('[id$=session-model-label]').text()).toBe('Model')
    expect(wrapper.find('[id$=session-model-label]').classes()).toContain('sr-only')
    expect(wrapper.find('[id$=session-mode-label]').text()).toBe('Permission mode')
    expect(model().text()).toBe('Small')
    expect(mode().text()).toBe('Ask')

    async function pick(menu: string, label: string) {
      await wrapper.find(`[id$=${menu}]`).trigger('keydown', { key: 'ArrowDown' })
      await settle()
      const option = wrapper.findAll(`[id$=${menu}-list] [role=option]`).find((o) => o.text() === label)!
      await option.trigger('mousedown')
      await settle()
    }

    // The new value once the agent switched.
    await pick('session-model', 'Big')
    const puts = () => calls.filter((c) => c.path === '/api/sessions/S1/model')
    expect(puts()[0]!.method).toBe('PUT')
    expect(JSON.parse(puts()[0]!.body!)).toEqual({ model: 'm2' })
    expect(model().text()).toBe('Small')
    switched.give({ status: 200, body: { model: 'm2' } })
    await settle()
    expect(model().text()).toBe('Big')

    // Refused: the old value, and why.
    await pick('session-model', 'Small')
    expect(model().text()).toBe('Big')
    expect(byTest('switch-error').text()).toBe("The agent didn't accept this setting: no")

    await pick('session-mode', 'Plan')
    expect(mode().text()).toBe('Plan')

    // Empty or null lists: no chip.
    await send(ev(6, 'state', { state: 'running', models: null, model: null, modes: [], mode: null }))
    expect(byTest('model-menu').exists()).toBe(false)
    expect(byTest('mode-menu').exists()).toBe(false)
  })

  it('switches the effort, and follows the model', async () => {
    const switched = later()
    const EFFORT = 'PUT /api/sessions/S1/effort'
    answer(EFFORT, switched.reply, error(424, 'AGENT_REJECTED', 'no'))
    const efforts = [
      { id: 'low', name: 'Low' },
      { id: 'high', name: 'High' },
    ]
    const models = [
      { id: 'm1', name: 'Small' },
      { id: 'm2', name: 'Big' },
    ]
    await openS1(viewOf({ models, model: 'm1', efforts, effort: 'low' }))
    const effort = () => wrapper.find('[id$=session-effort]')
    async function pick(label: string) {
      await effort().trigger('keydown', { key: 'ArrowDown' })
      await settle()
      const options = wrapper.findAll('[id$=session-effort-list] [role=option]')
      await options.find((o) => o.text() === label)!.trigger('mousedown')
      await settle()
    }

    // The new value once the agent switched.
    await pick('High')
    const puts = calls.filter((c) => c.path === '/api/sessions/S1/effort')
    expect(puts.map((c) => [c.method, JSON.parse(c.body!)])).toEqual([['PUT', { effort: 'high' }]])
    expect(effort().text()).toBe('Low')
    switched.give({ status: 200, body: { effort: 'high' } })
    await settle()
    expect(effort().text()).toBe('High')

    // Refused: the old value, and why.
    await pick('Low')
    expect(effort().text()).toBe('High')
    expect(byTest('switch-error').text()).toBe("The agent didn't accept this setting: no")

    // Another model has other efforts, or none.
    await send(ev(6, 'model_changed', { model: 'm2' }))
    const others = [{ id: 'max', name: 'Max' }, efforts[0]]
    await send(ev(7, 'effort_changed', { efforts: others, effort: 'max' }))
    expect(effort().text()).toBe('Max')
    await effort().trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const offered = wrapper.findAll('[id$=session-effort-list] [role=option]')
    expect(offered.map((o) => o.text())).toEqual(['Max', 'Low'])
    await send(ev(8, 'effort_changed', { efforts: [], effort: null }))
    expect(byTest('effort-menu').exists()).toBe(false)

    // `session.state` has both; an older core's has neither.
    const state = { state: 'running', models, model: 'm2', modes: [], mode: null }
    await send(ev(9, 'state', { ...state, efforts, effort: 'low' }))
    expect(effort().text()).toBe('Low')
    await send(ev(10, 'state', state))
    expect(byTest('effort-menu').exists()).toBe(false)
    expect(byTest('model-menu').exists()).toBe(true)
  })

  it('no meter before the agent reports', async () => {
    await openS1(viewOf({ usage: null }))
    expect(byTest('chat-input').exists()).toBe(true)
    expect(byTest('context-meter').exists()).toBe(false)
  })

  it('the meter follows the latest report', async () => {
    const meter = () => byTest('context-meter')
    const percent = () => byTest('context-percent')

    await openS1(viewOf({ usage: { used: 46210, size: 200000 } }))
    expect(percent().text()).toBe('Ctx 23%')
    expect(meter().attributes('data-tip')).toBe('46k / 200k tokens')
    const el = meter().element

    // A report of 0 shows 0%, in the same element.
    await send(ev(6, 'usage', { used: 0, size: 200000 }))
    expect(percent().text()).toBe('Ctx 0%')
    expect(meter().element).toBe(el)
    expect(meter().attributes('data-tip')).toBe('0 / 200k tokens')

    // Another model keeps the last report.
    await send(ev(7, 'model_changed', { model: 'm2' }))
    expect(percent().text()).toBe('Ctx 0%')
    expect(meter().attributes('data-tip')).toBe('0 / 200k tokens')

    // Ended: the ended bar, no meter.
    await send(ev(8, 'updated', sessionOf('S1', { state: 'ended' })))
    expect(byTest('ended').exists()).toBe(true)
    expect(meter().exists()).toBe(false)
  })

  it('an ended conversation has no meter', async () => {
    const ended = { state: 'ended' as const }
    await openS1(viewOf({ usage: null }, ended), ended)
    expect(byTest('ended').exists()).toBe(true)
    expect(byTest('context-meter').exists()).toBe(false)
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

describe('details, the ended bar and resuming', () => {
  let writeText: ReturnType<typeof vi.fn>

  beforeEach(() => {
    writeText = vi.fn()
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
  })

  afterEach(() => {
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
  })

  const menu = () => byTest('more-menu')
  const isOpen = () => (menu().element as HTMLElement).dataset.shownPopover !== undefined

  it('more menu shows details and End', async () => {
    answer(
      'POST /api/sessions/S1/end',
      error(409, 'BUSY', 'Try again in a moment.'),
      { status: 202, body: {} },
    )
    await openS1(viewOf({}, { agentSessionId: 'abc-123', cwd: 'D:\\work\\x' }), {
      state: 'running',
      agentSessionId: 'abc-123',
      cwd: 'D:\\work\\x',
    })
    const more = byTest('more')
    expect(more.attributes('aria-label')).toBe('Conversation details')
    expect(more.attributes('data-tip')).toBe('Conversation details')
    expect(more.attributes('aria-haspopup')).toBe('dialog')
    expect(more.attributes('aria-expanded')).toBe('false')
    // On the composer's toolbar.
    expect(more.element.closest('[data-test=chat]')).not.toBeNull()

    await more.trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    expect(more.attributes('aria-expanded')).toBe('true')
    expect(menu().find('[data-test=session-agent]').text()).toBe('work')
    expect(menu().text()).toContain('Session ID')
    expect(menu().find('[data-test=session-id]').text()).toBe('abc-123')
    expect(menu().find('[data-test=session-cwd]').text()).toBe('D:\\work\\x')

    // Copy: the session id.
    vi.useFakeTimers()
    const copy = () => menu().find('[data-test=copy-id]')
    expect(copy().text()).toBe('Copy')
    writeText.mockResolvedValue(undefined)
    await copy().trigger('click')
    await vi.advanceTimersByTimeAsync(0)
    expect(writeText).toHaveBeenCalledWith('abc-123')
    vi.useRealTimers()

    // End: the core's message when refused; asked again, it is posted.
    const end = () => menu().find('[data-test=end-session]')
    expect(end().text()).toBe('End')
    await end().trigger('click')
    await settle()
    expect(menu().find('[data-test=end-error]').text()).toBe('Try again in a moment.')
    await end().trigger('click')
    await settle()
    const posted = calls.filter((c) => c.path === '/api/sessions/S1/end')
    expect(posted).toHaveLength(2)
    expect(posted[1]!.method).toBe('POST')

    // Escape closes it and gives the focus back to the button.
    ;(menu().element as HTMLElement).focus()
    await menu().trigger('keydown', { key: 'Escape' })
    await settle()
    expect(isOpen()).toBe(false)
    expect(document.activeElement).toBe(byTest('more').element)
    // The conversation scrolling as an answer arrives leaves it open; the page scrolling does not.
    await byTest('more').trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    byTest('scroller').element.dispatchEvent(new Event('scroll'))
    await send(ev(6, 'turn_started'), ev(7, 'text', { messageId: 'm1', delta: 'more' }))
    expect(isOpen()).toBe(true)
    document.dispatchEvent(new Event('scroll'))
    await settle()
    expect(isOpen()).toBe(false)
    // A click elsewhere closes it too.
    await byTest('more').trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    byTest('chat-input').element.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    await settle()
    expect(isOpen()).toBe(false)
  })

  it('ended bar', async () => {
    const ended = { state: 'ended' as const, agentSessionId: 'abc-123', cwd: '/w/x' }
    await openS1(viewOf({}, ended), ended)
    const bar = byTest('ended')
    expect(bar.find('[data-test=ended-text]').text()).toBe('This conversation has ended.')
    expect(bar.find('[data-test=exited]').exists()).toBe(false)
    const resume = bar.find('[data-test=resume]')
    expect(resume.attributes('aria-label')).toBe('Resume conversation')
    expect(resume.attributes('data-tip')).toBe('Resume conversation')
    expect(resume.attributes('disabled')).toBeUndefined()
    expect(byTest('chat-input').exists()).toBe(false)
    expect(byTest('chat').exists()).toBe(false)

    // The same details button, without End.
    await bar.find('[data-test=more]').trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    expect(menu().find('[data-test=session-agent]').text()).toBe('work')
    expect(menu().find('[data-test=session-id]').text()).toBe('abc-123')
    expect(menu().find('[data-test=copy-id]').exists()).toBe(true)
    expect(menu().find('[data-test=session-cwd]').text()).toBe('/w/x')
    expect(menu().find('[data-test=end-session]').exists()).toBe(false)

    // The agent exited by itself: why, in place of the sentence.
    await send(ev(6, 'updated', sessionOf('S1', { ...ended, exitReason: 'exit code 1: boom' })))
    expect(byTest('exited').text()).toBe('work exited: exit code 1: boom')
    expect(byTest('ended-text').exists()).toBe(false)
  })

  it('resume disabled says why and opens agent settings', async () => {
    const off = {
      state: 'ended' as const,
      resumable: { ok: false, reason: 'Not signed in' },
      agentStatus: 'not_signed_in' as const,
      agentHint: 'Sign in from Agent settings.',
    }
    await openS1(viewOf({ models: null, modes: null }, off), off)
    expect(byTest('resume').attributes('disabled')).toBeDefined()
    expect(byTest('not-resumable').text()).toBe('Not signed in. Sign in from Agent settings.')
    const settings = byTest('open-agent-settings')
    expect(settings.text()).toBe('Agent settings')
    await settings.trigger('click')
    await settle()
    expect([ui.dialog, ui.section]).toEqual(['settings', 'agents'])
    wrapper.unmount()

    // The agent is fine, the folder is not: the core's reason, no way to Agent settings.
    const why = "/w doesn't exist or isn't a folder."
    const moved = { state: 'ended' as const, resumable: { ok: false, reason: why } }
    sessionsState.sessions = null
    await openS1(viewOf({}, moved), moved)
    expect(byTest('resume').attributes('disabled')).toBeDefined()
    expect(byTest('not-resumable').text()).toBe(why)
    expect(byTest('open-agent-settings').exists()).toBe(false)
    wrapper.unmount()

    // The history can't be read.
    sessionsState.sessions = null
    await openS1(viewOf({ unavailable: true }, { state: 'ended' }), { state: 'ended' })
    expect(byTest('items-unavailable').text()).toBe(
      "This conversation's history is no longer available.",
    )
    expect(byTest('resume').attributes('disabled')).toBeDefined()
  })

  it('resuming fades and shows progress on the bar', async () => {
    const resumed = later()
    answer(
      'POST /api/sessions/S1/resume',
      resumed.reply,
      error(424, 'AGENT_START_FAILED', 'boom'),
    )
    await openS1(viewOf({ items: [{ type: 'user', text: 'before' }] }, { state: 'ended' }), {
      state: 'ended',
    })
    const body = () => byTest('conversation-body')
    expect(body().attributes('data-resuming')).toBe('false')
    expect(byTest('resume-progress').exists()).toBe(false)

    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: viewOf({ items: [{ type: 'user', text: 'before' }], seq: 20 }),
    })
    await byTest('resume').trigger('click')
    await settle()
    expect(body().attributes('data-resuming')).toBe('true')
    expect(body().classes()).toContain('opacity-50')
    // The progress line is on the bar itself, not on top of the conversation.
    const progress = byTest('resume-progress')
    expect(progress.element.closest('[data-test=ended]')).not.toBeNull()
    expect(progress.classes()).toEqual(
      expect.arrayContaining(['animate-indeterminate', 'motion-reduce:hidden']),
    )
    expect(byTest('resuming').text()).toBe('Resuming… reading the conversation and starting work')
    expect(byTest('resume').attributes('disabled')).toBeDefined()

    // Resumed: read again, the composer back, and (on a wide screen) focused.
    const reads = () => calls.filter((c) => c.path === '/api/sessions/S1/items').length
    const before = reads()
    resumed.give({ status: 200, body: sessionOf('S1', { state: 'running' }) })
    await settle()
    expect(reads()).toBe(before + 1)
    expect(byTest('ended').exists()).toBe(false)
    expect(body().attributes('data-resuming')).toBe('false')
    expect(document.activeElement).toBe(byTest('chat-input').element)

    // Refused: the transition ends; why, and Retry.
    await send(ev(21, 'updated', sessionOf('S1', { state: 'ended' })))
    await byTest('resume').trigger('click')
    await settle()
    expect(body().attributes('data-resuming')).toBe('false')
    expect(byTest('resume-progress').exists()).toBe(false)
    expect(byTest('resume-error').text()).toContain("Couldn't resume: boom")
    expect(byTest('resume-retry').text()).toBe('Retry')
  })

  it('a narrow screen does not focus the field after resuming', async () => {
    setScreenWidth(375)
    answer('POST /api/sessions/S1/resume', {
      status: 200,
      body: sessionOf('S1', { state: 'running' }),
    })
    await openS1(viewOf({}, { state: 'ended' }), { state: 'ended' })
    answer('GET /api/sessions/S1/items', { status: 200, body: viewOf({ seq: 20 }) })
    await byTest('resume').trigger('click')
    await settle()
    expect(byTest('chat-input').exists()).toBe(true)
    expect(document.activeElement).not.toBe(byTest('chat-input').element)
  })
})

describe('leaving a conversation while it is resumed (PRD-48)', () => {
  /** S1 (ended) shown and being resumed, S2 (ended) beside it; the resume is still to answer. */
  async function resumingS1() {
    const resumed = later()
    answer('POST /api/sessions/S1/resume', resumed.reply)
    await openS1(viewOf({ items: [{ type: 'user', text: 'one' }] }, { state: 'ended' }), {
      state: 'ended',
    })
    sessionsState.sessions = [sessionOf('S2'), sessionOf('S1')]
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: { ...viewOf({ items: [{ type: 'user', text: 'two' }] }), session: sessionOf('S2') },
    })
    await byTest('resume').trigger('click')
    await settle()
    expect(byTest('resuming').exists()).toBe(true)
    return resumed
  }
  async function go(id: string) {
    await router.push(`/sessions/${id}`)
    await settle()
  }
  const runsAgain = () =>
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: viewOf({ items: [{ type: 'user', text: 'one' }], seq: 20 }),
    })

  it('it still says so on coming back, and then finishes as usual', async () => {
    const resumed = await resumingS1()
    await go('S2')
    expect(byTest('ended').exists()).toBe(true)
    expect(byTest('resuming').exists()).toBe(false)
    await go('S1')
    expect(byTest('resuming').text()).toBe('Resuming… reading the conversation and starting work')
    expect(byTest('resume').attributes('disabled')).toBeDefined()

    runsAgain()
    resumed.give({ status: 200, body: sessionOf('S1', { state: 'running' }) })
    await settle()
    expect(wrapper.findAll('[data-test=resumed-notice]')).toHaveLength(1)
    expect(document.activeElement).toBe(byTest('chat-input').element)
    expect(calls.filter((c) => c.path === '/api/sessions/S1/resume')).toHaveLength(1)
  })

  it('why it failed and Retry are still there on coming back', async () => {
    const resumed = await resumingS1()
    resumed.give(error(424, 'AGENT_START_FAILED', 'boom'))
    await settle()
    await go('S2')
    expect(byTest('resume-error').exists()).toBe(false)
    await go('S1')
    expect(byTest('resume-error').text()).toContain("Couldn't resume: boom")
    expect(byTest('resume-retry').exists()).toBe(true)
  })

  it('resumed after leaving: the one shown gets no line and keeps the focus', async () => {
    const resumed = await resumingS1()
    await go('S2')
    const focused = byTest('more').element as HTMLElement
    focused.focus()
    runsAgain()
    resumed.give({ status: 200, body: sessionOf('S1', { state: 'running' }) })
    await settle()
    expect(sessionsState.sessions!.find((s) => s.id === 'S1')!.state).toBe('running')
    expect(byTest('resumed-notice').exists()).toBe(false)
    expect(document.activeElement).toBe(focused)

    await go('S1')
    expect(byTest('chat-input').exists()).toBe(true)
    expect(byTest('resumed-notice').exists()).toBe(false)
  })
})

describe('a conversation opened while it is resumed, not read yet (PRD-48)', () => {
  const OLD = [{ type: 'user', text: 'before' }]
  const reads = () => calls.filter((c) => c.path === '/api/sessions/S1/items').length
  const itemsOf = (state: 'ended' | 'running', over: Record<string, unknown> = {}) => ({
    status: 200,
    body: viewOf({ items: OLD, seq: 20, ...over }, { state }),
  })
  const resumedS1 = { status: 200, body: sessionOf('S1', { state: 'running' }) }
  const refused = error(424, 'AGENT_START_FAILED', 'boom')
  const disabled = (name: string) => byTest(name).attributes('disabled') !== undefined

  /** S2 shown, S1 (ended, never read) being resumed; the resume is still to answer. */
  async function resumingFromS2() {
    const resumed = later()
    answer('POST /api/sessions/S1/resume', resumed.reply)
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S2'), sessionOf('S1')], seq: 0, run: 'R' },
    })
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: { ...viewOf(), session: sessionOf('S2') },
    })
    await open('/sessions/S2')
    lastSocket().serverOpen()
    lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    void startResume('local', 'S1')
    await settle()
    return resumed
  }
  async function openResuming() {
    const resumed = await resumingFromS2()
    await router.push('/sessions/S1')
    await settle()
    return resumed
  }

  it('is not read; says it is read and, below, that it is resumed', async () => {
    await openResuming()
    expect(reads()).toBe(0)
    expect(byTest('items-loading').text()).toBe('Reading the conversation from work…')
    expect(byTest('resuming').text()).toBe('Resuming… reading the conversation and starting work')
    expect(disabled('resume')).toBe(true)
    expect(byTest('chat-input').exists()).toBe(false)
  })

  it('resumed: read once, the line at the end and the field focused', async () => {
    const resumed = await openResuming()
    answer('GET /api/sessions/S1/items', itemsOf('running'))
    resumed.give(resumedS1)
    await settle()
    expect(reads()).toBe(1)
    expect(byTest('items').text()).toContain('before')
    expect(byTest('resumed-notice').element).toBe(byTest('items').element.lastElementChild)
    expect(byTest('ended').exists()).toBe(false)
    expect(document.activeElement).toBe(byTest('chat-input').element)
  })

  it('resumed: the bar stays until the content is there', async () => {
    const resumed = await openResuming()
    const items = later()
    answer('GET /api/sessions/S1/items', items.reply)
    // What was below at any moment, also between two frames.
    const missing: boolean[] = []
    const watching = new MutationObserver(() =>
      missing.push(!byTest('ended').exists() && !byTest('chat').exists()),
    )
    watching.observe(document.body, { childList: true, subtree: true })
    resumed.give(resumedS1)
    await settle()
    expect(reads()).toBe(1)
    expect(sessionsState.sessions!.find((s) => s.id === 'S1')!.state).toBe('running')
    expect(byTest('resuming').exists()).toBe(true)
    expect(byTest('chat-input').exists()).toBe(false)
    items.give(itemsOf('running'))
    await settle()
    watching.disconnect()
    expect(byTest('ended').exists()).toBe(false)
    expect(byTest('chat-input').exists()).toBe(true)
    expect(missing).not.toContain(true)
  })

  it('failed: says why at once; Retry and Resume wait for the old content', async () => {
    const resumed = await openResuming()
    const items = later()
    answer('GET /api/sessions/S1/items', items.reply)
    expect(reads()).toBe(0)
    resumed.give(refused)
    await settle()
    expect(reads()).toBe(1)
    expect(byTest('items-loading').exists()).toBe(true)
    expect(byTest('resume-error').text()).toContain("Couldn't resume: boom")
    expect(byTest('resuming').exists()).toBe(false)
    expect(disabled('resume-retry')).toBe(true)
    expect(disabled('resume')).toBe(true)

    items.give(itemsOf('ended'))
    await settle()
    expect(reads()).toBe(1)
    expect(byTest('items').text()).toContain('before')
    expect(byTest('resume-error').text()).toContain("Couldn't resume: boom")
    expect(disabled('resume-retry')).toBe(false)
    expect(disabled('resume')).toBe(false)
    expect(byTest('resume').attributes('aria-label')).toBe('Resume conversation')
  })

  it('failed with its history gone: only that it is gone', async () => {
    const resumed = await openResuming()
    answer('GET /api/sessions/S1/items', itemsOf('ended', { items: [], unavailable: true }))
    resumed.give(refused)
    await settle()
    expect(byTest('items-unavailable').text()).toBe(
      "This conversation's history is no longer available.",
    )
    expect(disabled('resume')).toBe(true)
    expect(byTest('resume-error').exists()).toBe(false)
    expect(byTest('resume-retry').exists()).toBe(false)
  })

  it('resumed before it is opened: opens as any other', async () => {
    const resumed = await resumingFromS2()
    answer('GET /api/sessions/S1/items', itemsOf('running'))
    resumed.give(resumedS1)
    await settle()
    const focused = document.body.appendChild(document.createElement('button'))
    focused.focus()
    await router.push('/sessions/S1')
    await settle()
    expect(byTest('items').text()).toContain('before')
    expect(byTest('chat-input').exists()).toBe(true)
    expect(byTest('resumed-notice').exists()).toBe(false)
    expect(document.activeElement).toBe(focused)
    focused.remove()
  })
})

// After Resume, a line at the end of the conversation on this screen only, until the next
// message, the end, another session or a dropped connection (PRD-13).
describe('the resumed line (PRD-13)', () => {
  const ITEMS = [
    { type: 'user', text: 'before' },
    { type: 'assistant', text: 'old answer' },
  ]

  /** S1 ended with `items`, then resumed; the list and the items are read as running after. */
  async function resumeS1(items: unknown[] = ITEMS) {
    answer('POST /api/sessions/S1/resume', {
      status: 200,
      body: sessionOf('S1', { state: 'running' }),
    })
    await openS1(viewOf({ items }, { state: 'ended' }), { state: 'ended' })
    expect(byTest('resumed-notice').exists()).toBe(false)
    answer('GET /api/sessions/S1/items', { status: 200, body: viewOf({ items, seq: 20 }) })
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1', { state: 'running' })], seq: 0, run: 'R' },
    })
    await byTest('resume').trigger('click')
    await settle()
  }

  it('the resumed line shows at the end', async () => {
    await resumeS1()
    const line = byTest('resumed-notice')
    expect(line.text()).toBe('Resumed this conversation.')
    expect(line.element).toBe(wrapper.find('[data-test=items]').element.lastElementChild)
    expect(line.classes()).toEqual(expect.arrayContaining(['text-center', 'text-[12.5px]']))
    expect(line.attributes('data-find')).toBeUndefined()
    // It is not an item.
    expect(wrapper.findAll('[data-test=item]').map((w) => w.attributes('data-index'))).toEqual([
      '0',
      '1',
    ])
  })

  it('a reader at the bottom stays there when the line shows', async () => {
    answer('POST /api/sessions/S1/resume', {
      status: 200,
      body: sessionOf('S1', { state: 'running' }),
    })
    await openS1(viewOf({ items: ITEMS }, { state: 'ended' }), { state: 'ended' })
    // jsdom has no layout: what matters is that the last scroll down came with the line there.
    const scroller = byTest('scroller').element as HTMLElement
    const lineThen: boolean[] = []
    scroller.scrollTo = (() =>
      lineThen.push(scroller.querySelector('[data-test=resumed-notice]') !== null)) as never
    answer('GET /api/sessions/S1/items', { status: 200, body: viewOf({ items: ITEMS, seq: 20 }) })
    await byTest('resume').trigger('click')
    await settle()
    expect(byTest('resumed-notice').exists()).toBe(true)
    expect(lineThen[lineThen.length - 1]).toBe(true)
  })

  it('a resumed empty conversation shows only the line', async () => {
    answer('POST /api/sessions/S1/resume', {
      status: 200,
      body: sessionOf('S1', { state: 'running' }),
    })
    await openS1(viewOf({ items: [] }, { state: 'ended' }), { state: 'ended' })
    expect(byTest('no-content').exists()).toBe(true)
    answer('GET /api/sessions/S1/items', { status: 200, body: viewOf({ items: [], seq: 20 }) })
    await byTest('resume').trigger('click')
    await settle()
    expect(byTest('no-content').exists()).toBe(false)
    expect(byTest('resumed-notice').exists()).toBe(true)
    expect(wrapper.findAll('[data-test=items] > li')).toHaveLength(1)
  })

  it('a dropped connection takes the line', async () => {
    await resumeS1()
    expect(byTest('resumed-notice').exists()).toBe(true)
    lastSocket().serverClose(1006)
    await settle()
    expect(byTest('resumed-notice').exists()).toBe(false)

    // Reconnected, the missed events sent again: no resync, and the line does not come back.
    await new Promise((r) => setTimeout(r, RECONNECT_MS + 50))
    await settle()
    lastSocket().serverOpen()
    lastSocket().serverSend({ machine: 'local', seq: 21, type: 'hello', session: null, data: { run: 'R' } })
    await send(ev(22, 'usage', { used: 1, size: 10 }))
    expect(byTest('resumed-notice').exists()).toBe(false)
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('a resync takes the line', async () => {
    await resumeS1()
    expect(byTest('resumed-notice').exists()).toBe(true)
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(byTest('resumed-notice').exists()).toBe(false)
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('a message not sent takes the line', async () => {
    await resumeS1()
    expect(byTest('resumed-notice').exists()).toBe(true)
    await send(
      ev(21, 'prompt_queued', { queueId: 'p1', text: 'go' }),
      ev(22, 'prompt_dropped', { queueId: 'p1' }),
    )
    expect(byTest('resumed-notice').exists()).toBe(false)
    // The message not sent sits in the turn; its groups opened to see it.
    await unfold()
    expect(byTest('not-sent').exists()).toBe(true)
  })
})

afterEach(() => {
  vi.useRealTimers()
})

describe('the reader’s place', () => {
  const at = (scrollHeight: number, scrollTop: number, clientHeight: number) => ({
    scrollHeight,
    scrollTop,
    clientHeight,
  })

  it('jump to latest after 120px', async () => {
    // The pure rule: more than 120px above the bottom is scrolled up.
    expect(isScrolledUp(at(1000, 379, 500))).toBe(true) // 121
    expect(isScrolledUp(at(1000, 380, 500))).toBe(false) // 120
    expect(isScrolledUp(at(500, 0, 500))).toBe(false)

    // In the view: scrolled up, new content does not scroll and Jump to latest shows; at the
    // bottom it follows. jsdom has no layout, so the sizes are set by hand.
    await openS1(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    const scroller = byTest('scroller').element as HTMLElement
    const scrollTo = vi.fn()
    scroller.scrollTo = scrollTo as never
    const size = (scrollTop: number) => {
      Object.defineProperty(scroller, 'scrollHeight', { value: 1000, configurable: true })
      Object.defineProperty(scroller, 'clientHeight', { value: 500, configurable: true })
      scroller.scrollTop = scrollTop
    }
    size(379)
    await byTest('scroller').trigger('scroll')
    const jump = () => byTest('jump-latest')
    expect(jump().attributes('aria-label')).toBe('Jump to latest')
    expect(jump().attributes('data-tip')).toBe('Jump to latest')
    await send(ev(6, 'text', { messageId: 'm1', delta: 'more' }))
    expect(scrollTo).not.toHaveBeenCalled()
    expect(jump().exists()).toBe(true)

    // Jump to latest goes down (smoothly, unless motion is to be reduced).
    await jump().trigger('click')
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: 'smooth' })
    expect(jump().exists()).toBe(false)

    size(380)
    await byTest('scroller').trigger('scroll')
    scrollTo.mockClear()
    await send(ev(7, 'text', { messageId: 'm1', delta: ' and more' }))
    expect(scrollTo).toHaveBeenCalledWith({ top: 1000, behavior: 'auto' })
    expect(jump().exists()).toBe(false)
  })

  it('an event before the scroll event does not take a reader who scrolled up back down', async () => {
    // Setting scrollTop takes effect at once, but its scroll event comes a frame later; an event
    // that lands in between (here one that changes nothing but `seq`) finds the reader up there.
    await openS1(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    const scroller = byTest('scroller').element as HTMLElement
    const scrollTo = vi.fn()
    scroller.scrollTo = scrollTo as never
    Object.defineProperty(scroller, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(scroller, 'clientHeight', { value: 500, configurable: true })
    scroller.scrollTop = 500
    await byTest('scroller').trigger('scroll')
    expect(byTest('jump-latest').exists()).toBe(false)

    scroller.scrollTop = 10
    await send(ev(6, 'patch', { pinnedAt: null }))
    expect(scrollTo).not.toHaveBeenCalled()
    expect(scroller.scrollTop).toBe(10)
    expect(byTest('jump-latest').exists()).toBe(true)
  })

  it('a reader at the bottom keeps following when the scrolled area gets shorter', async () => {
    // The task list opening or the window made smaller moves nothing and sends no scroll event.
    await openS1(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    const scroller = byTest('scroller').element as HTMLElement
    const scrollTo = vi.fn()
    scroller.scrollTo = scrollTo as never
    Object.defineProperty(scroller, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(scroller, 'clientHeight', { value: 500, configurable: true })
    scroller.scrollTop = 500
    await byTest('scroller').trigger('scroll')

    Object.defineProperty(scroller, 'clientHeight', { value: 300, configurable: true })
    await send(ev(6, 'text', { messageId: 'm1', delta: 'more' }))
    expect(scrollTo).toHaveBeenCalledWith({ top: 1000, behavior: 'auto' })
    expect(byTest('jump-latest').exists()).toBe(false)
  })
})

describe('renaming from the narrow bar', () => {
  // Nothing in the bar can be focused while it is hidden.
  beforeEach(() => resizeTo(375))
  const bar = () => byTest('narrow-bar')
  const nameBtn = () => bar().find('[data-test=narrow-rename]')
  const field = () => bar().find('[data-test=rename-input]')
  const shownError = () => byTest('narrow-rename-error')
  const puts = () => calls.filter((c) => c.method === 'PUT').map((c) => [c.path, c.body])

  it('narrow title is a button', async () => {
    await openS1()
    const title = bar().get('[data-test=narrow-title]')
    expect(title.element.tagName).toBe('H1')
    const btn = title.get('button')
    expect(btn.attributes('data-test')).toBe('narrow-rename')
    expect(btn.attributes('type')).toBe('button')
    expect(btn.attributes('data-tip')).toBe('Rename')
    expect(btn.attributes('aria-label')).toBeUndefined()
    expect(btn.text()).toBe('Title S1')
    expect(title.text()).toBe('Title S1')
    await send(ev(6, 'updated', sessionOf('S1', { state: 'running', title: '' })))
    expect(nameBtn().text()).toBe('New conversation')

    // The list button and the status mark do not rename.
    await bar().get('[data-test=open-list]').trigger('click')
    await bar().get('[role=img]').trigger('click')
    expect(field().exists()).toBe(false)
    ui.drawer = false

    await nameBtn().trigger('click')
    const el = field().element as HTMLInputElement
    expect(el.closest('[data-test=narrow-title]')).not.toBeNull()
    expect(nameBtn().exists()).toBe(false)
    expect(el.value).toBe('')
    expect(el.placeholder).toBe('New conversation')
    expect(document.activeElement).toBe(el)
  })

  it('narrow rename waits for session.updated', async () => {
    await openS1()
    await nameBtn().trigger('click')
    const el = field().element as HTMLInputElement
    expect(el.value).toBe('Title S1')
    expect([el.selectionStart, el.selectionEnd]).toEqual([0, 'Title S1'.length])

    const put = later()
    answer('PUT /api/sessions/S1/title', put.reply)
    await field().setValue('新')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(puts()).toEqual([['/api/sessions/S1/title', '{"title":"新"}']])
    expect(field().attributes('disabled')).toBeDefined()
    put.give({ status: 200, body: sessionOf('S1', { state: 'running', title: '新' }) })
    await settle()
    expect(field().exists()).toBe(true)
    await send(ev(6, 'updated', sessionOf('S1', { state: 'running', title: '新' })))
    expect(field().exists()).toBe(false)
    expect(nameBtn().text()).toBe('新')
    expect(document.activeElement).toBe(nameBtn().element)
  })

  it('narrow rename error', async () => {
    await openS1()
    answer('PUT /api/sessions/S1/title', error(400, 'BAD_REQUEST', "The name can't be empty."))
    await nameBtn().trigger('click')
    await field().setValue('Other')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(field().exists()).toBe(false)
    expect(nameBtn().text()).toBe('Title S1')
    const shown = shownError()
    expect(shown.attributes('role')).toBe('alert')
    expect(shown.text()).toBe("The name can't be empty.")
    expect(shown.isVisible()).toBe(true)
    await resizeTo(1024)
    expect(shown.isVisible()).toBe(false)
    await resizeTo(375)
    // Under the bar, above the scrolled area.
    expect(bar().element.nextElementSibling).toBe(shown.element)
    expect(shown.element.nextElementSibling!.contains(byTest('scroller').element)).toBe(true)
    // Gone on the next try.
    await nameBtn().trigger('click')
    expect(shownError().exists()).toBe(false)
    ;(field().element as HTMLInputElement).blur()
    await settle()
    expect(field().exists()).toBe(false)
    expect(document.activeElement).toBe(nameBtn().element)

    // Gone when another conversation shows.
    answer(
      'PUT /api/sessions/S1/title',
      error(400, 'BAD_REQUEST', 'The name can be at most 200 characters.'),
    )
    await nameBtn().trigger('click')
    await field().setValue('Other')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(shownError().text()).toBe('The name can be at most 200 characters.')
    await showS2()
    expect(shownError().exists()).toBe(false)
    expect(nameBtn().text()).toBe('Title S2')

    // Leaving the field cancels; unreachable or a 500 shows no error here.
    await router.push('/sessions/S1')
    await settle()
    await nameBtn().trigger('click')
    await field().setValue('Other')
    ;(field().element as HTMLInputElement).blur()
    await settle()
    expect(field().exists()).toBe(false)
    expect(nameBtn().text()).toBe('Title S1')
    for (const reply of ['network-error', error(500, 'INTERNAL', 'boom')] as const) {
      answer('PUT /api/sessions/S1/title', reply)
      await nameBtn().trigger('click')
      await field().setValue('Other')
      await field().trigger('keydown', { key: 'Enter' })
      await settle()
      // The app says it can't reach the core.
      expect(byTest('unreachable').exists()).toBe(true)
      expect(shownError().exists()).toBe(false)
      session.phase = 'ready'
      await settle()
      expect(field().exists()).toBe(false)
      expect(nameBtn().text()).toBe('Title S1')
      expect(shownError().exists()).toBe(false)
    }
  })

  it('switching conversation ends renaming', async () => {
    await openS1()
    await nameBtn().trigger('click')
    await field().setValue('Half typed')
    await showS2()
    expect(field().exists()).toBe(false)
    expect(nameBtn().text()).toBe('Title S2')
    expect(puts()).toEqual([])
  })
})

/** S2 on the list too, then shown. */
async function showS2() {
  if (!sessionsState.sessions!.some((s) => s.id === 'S2')) {
    sessionsState.sessions = [sessionOf('S2', { state: 'running' }), ...sessionsState.sessions!]
  }
  answer('GET /api/sessions/S2/items', {
    status: 200,
    body: { ...viewOf(), session: sessionOf('S2', { state: 'running' }) },
  })
  await router.push('/sessions/S2')
  await settle()
}

describe('a conversation of another machine (PRD-33)', () => {
  const box = {
    id: 'a',
    name: 'box',
    target: 'wc@box',
    os: 'linux',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.8.0',
    remoteApi: 1,
  }
  const remote = (path: string) => `/api/machines/a/api${path}`

  /** Signed in with machine `a`, whose S1 (running, this Hub's) is open on `/m/a/sessions/S1`. */
  async function openRemote(
    view: ReturnType<typeof viewOf> = viewOf(),
    list: Record<string, unknown> = {},
    machine: Record<string, unknown> = {},
  ) {
    answer('GET /api/auth/state', state(true, true))
    const s = sessionOf('S1', { state: 'running', owner: LAUNCH })
    answer('GET /api/machines', {
      status: 200,
      body: { machines: [{ ...box, ...machine }], configHosts: [] },
    })
    answer(`GET ${remote('/sessions')}`, {
      status: 200,
      body: { sessions: [s], seq: 4, run: 'Ra', ...list },
    })
    answer('GET /api/launches', { status: 200, body: { owners: [LAUNCH] } })
    answer(`GET ${remote('/agents')}`, { status: 200, body: { agents: [agent] } })
    answer(`GET ${remote('/sessions/S1/items')}`, {
      status: 200,
      body: { ...view, session: { ...view.session, owner: view.session.owner && LAUNCH } },
    })
    await open('/m/a/sessions/S1')
    lastSocket().serverOpen()
    lastSocket().serverSend({
      machine: 'local',
      seq: 0,
      type: 'hello',
      session: null,
      data: { run: 'R', machines: { a: 'Ra' } },
    })
    await settle()
  }

  it('keeps its draft under the machine and its id (PRD-37)', async () => {
    await openRemote(viewOf({ items: [{ type: 'user', text: 'over there' }] }))
    vi.useFakeTimers()
    await byTest('chat-input').setValue('far')
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS)
    vi.useRealTimers()
    expect(JSON.parse(localStorage.getItem(DRAFT_STORAGE_KEY)!)).toEqual({ 'a/S1': 'far' })
  })

  it('opens on its own address and reads it from that machine (V16)', async () => {
    expect(sessionRoute('local', 'S1')).toBe('/sessions/S1')
    expect(sessionRoute('a', 'S1')).toBe('/m/a/sessions/S1')
    await openRemote(viewOf({ items: [{ type: 'user', text: 'over there' }] }))
    expect(byTest('conversation').exists()).toBe(true)
    expect(byTest('items').text()).toContain('over there')
    const items = calls.filter((c) => c.path.endsWith('/sessions/S1/items')).map((c) => c.path)
    expect(items).toEqual([remote('/sessions/S1/items')])
  })

  it('every call about it goes to that machine (V18)', async () => {
    const accepted = { status: 202, body: {} }
    answer(`POST ${remote('/sessions/S1/prompts')}`, { status: 202, body: { queueId: 'p1' } })
    answer(`POST ${remote('/sessions/S1/interrupt')}`, accepted)
    answer(`POST ${remote('/sessions/S1/requests/r1')}`, { status: 204 })
    answer(`POST ${remote('/sessions/S1/background/b1/stop')}`, accepted)
    await openRemote(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    const send = async (...events: unknown[]) => {
      for (const e of events) lastSocket().serverSend({ ...(e as object), machine: 'a' })
      await settle()
    }

    await byTest('chat-input').setValue('hello')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await settle()

    await send(ev(6, 'turn_started'))
    await byTest('stop').trigger('click')
    await settle()

    await send(
      ev(7, 'request', {
        requestId: 'r1',
        kind: 'permission',
        title: 'Run ls',
        body: null,
        options: [{ id: 'allow', label: 'Allow' }],
      }),
    )
    await byTest('request-option').trigger('click')
    await settle()

    await send(
      ev(8, 'state', {
        state: 'running',
        turnRunning: true,
        background: [{ id: 'b1', kind: 'shell', description: 'build', startedAt: null, stoppable: true }],
      }),
    )
    if (byTest('background-dock-toggle').attributes('aria-expanded') === 'false') {
      await byTest('background-dock-toggle').trigger('click')
    }
    await byTest('background-stop').trigger('click')
    await settle()

    const posts = calls.filter((c) => c.method === 'POST').map((c) => c.path)
    expect(posts).toEqual([
      remote('/sessions/S1/prompts'),
      remote('/sessions/S1/interrupt'),
      remote('/sessions/S1/requests/r1'),
      remote('/sessions/S1/background/b1/stop'),
    ])
  })

  const machineEvent = (seq: number, type: string, data: unknown) => ({
    machine: 'local',
    seq,
    type,
    session: null,
    data,
  })
  const itemReads = () => calls.filter((c) => c.path === remote('/sessions/S1/items')).length
  const offlineList = { seq: 0, run: '', offline: true }

  it("offline: not read; says so, in the composer's place too (V19)", async () => {
    await openRemote(viewOf(), offlineList, { state: 'offline', reason: 'unreachable' })
    expect(itemReads()).toBe(0)
    expect(byTest('machine-unreadable').text()).toBe(texts.machineOfflineConversation)
    expect(byTest('items-loading').exists()).toBe(false)
    expect(byTest('chat-input').exists()).toBe(false)
    expect(byTest('machine-readonly').text()).toBe(texts.machineOfflineComposer)
  })

  it('going offline keeps the content and takes the field away; back, it returns (V20)', async () => {
    await openRemote(viewOf({ items: [{ type: 'user', text: 'kept' }] }))
    const input = byTest('chat-input').element as HTMLTextAreaElement
    input.focus()
    expect(document.activeElement).toBe(input)

    lastSocket().serverSend(machineEvent(1, 'machine.state', { id: 'a', state: 'offline' }))
    await settle()
    expect(byTest('items').text()).toContain('kept')
    expect(byTest('chat-input').exists()).toBe(false)
    expect(byTest('machine-readonly').text()).toBe(texts.machineOfflineComposer)
    expect(document.activeElement).not.toBe(input)

    lastSocket().serverSend(machineEvent(2, 'machine.state', { id: 'a', state: 'connected' }))
    lastSocket().serverSend(machineEvent(3, 'machine.resync', { id: 'a' }))
    await settle()
    expect(byTest('machine-readonly').exists()).toBe(false)
    expect(byTest('chat-input').exists()).toBe(true)
    expect(byTest('items').text()).toContain('kept')
  })

  it('no Send now while the machine is offline (PRD-49)', async () => {
    await openRemote(
      viewOf({ turnRunning: true, canSendNow: true, queued: [{ queueId: 'p2', text: 'plan B' }] }),
    )
    expect(byTest('send-now').text()).toBe('Send now')
    lastSocket().serverSend(machineEvent(1, 'machine.state', { id: 'a', state: 'offline' }))
    await settle()
    expect(byTest('queued').text()).toBe('Queued')
    expect(byTest('send-now').exists()).toBe(false)
  })

  it('incompatible: read-only, saying why (V21)', async () => {
    await openRemote(viewOf({ items: [{ type: 'user', text: 'hi' }] }), {}, { compatible: false })
    expect(byTest('chat-input').exists()).toBe(false)
    expect(byTest('send').exists()).toBe(false)
    expect(byTest('machine-readonly').text()).toBe(texts.machineIncompatibleComposer)
  })

  it('updating: read-only until the update is over (PRD35-S5 V21)', async () => {
    await openRemote(viewOf({ items: [{ type: 'user', text: 'kept' }] }))
    const input = byTest('chat-input').element as HTMLTextAreaElement
    input.focus()

    lastSocket().serverSend(machineEvent(1, 'machine.update', { id: 'a', status: 'running' }))
    await settle()
    expect(byTest('chat-input').exists()).toBe(false)
    expect(byTest('machine-readonly').text()).toBe('This machine is updating.')
    expect(byTest('machine-readonly').text()).toBe(texts.machineUpdatingComposer)
    expect(document.activeElement).not.toBe(input)
    expect(byTest('items').text()).toContain('kept')

    lastSocket().serverSend(
      machineEvent(2, 'machine.update', { id: 'a', status: 'done', from: '0.8.0', to: '0.9.0' }),
    )
    await settle()
    expect(byTest('machine-readonly').exists()).toBe(false)
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('back online: the conversation that waited is read, from the bottom (V22)', async () => {
    await openRemote(viewOf(), offlineList, { state: 'offline' })
    expect(itemReads()).toBe(0)
    const scrollTo = vi.spyOn(Element.prototype, 'scrollTo')
    answer(`GET ${remote('/sessions')}`, {
      status: 200,
      body: {
        sessions: [sessionOf('S1', { state: 'running', owner: LAUNCH })],
        seq: 4,
        run: 'Ra',
      },
    })
    answer(`GET ${remote('/sessions/S1/items')}`, {
      status: 200,
      body: viewOf({ items: [{ type: 'user', text: 'there' }] }, { owner: LAUNCH }),
    })
    lastSocket().serverSend(machineEvent(1, 'machine.state', { id: 'a', state: 'connected' }))
    lastSocket().serverSend(machineEvent(2, 'machine.resync', { id: 'a' }))
    await settle()
    expect(itemReads()).toBe(1)
    expect(byTest('items').text()).toContain('there')
    expect(byTest('chat-input').exists()).toBe(true)
    // The first read is put at the bottom (the conversation view's `show`).
    expect(scrollTo).toHaveBeenLastCalledWith({ top: expect.any(Number), behavior: 'auto' })
    scrollTo.mockRestore()
  })

  it("opens a picture in a new tab through that machine", async () => {
    answer(`GET ${remote('/pictures/P1')}`, { status: 200, body: {} })
    const picture = {
      type: 'tool',
      title: 'Flow',
      ok: true,
      toolCallId: 'p1',
      kind: 'picture',
      target: 'Flow',
      input: null,
      output: 'Shown.',
      diff: null,
      truncated: false,
      picture: { id: 'P1', path: '/w/flow.html', title: 'Flow' },
    }
    await openRemote(viewOf({ items: [{ type: 'user', text: 'draw' }, picture] }))
    await unfold()
    expect(byTest('picture-open').attributes('href')).toBe(remote('/pictures/P1/view'))
  })

  it("an ended conversation's Agent settings are its machine's", async () => {
    const stuck = sessionOf('S1', {
      state: 'ended',
      agentStatus: 'cli_not_found',
      resumable: { ok: false, reason: null },
    })
    await openRemote(viewOf({ session: stuck }), { sessions: [stuck] })
    await byTest('open-agent-settings').trigger('click')
    await settle()
    expect([ui.dialog, ui.section]).toEqual(['settings', 'agents'])
    expect(ui.machine).toBe('a')
  })

  it('a machine removed takes its conversation off the page: the empty state', async () => {
    await openRemote(viewOf({ items: [{ type: 'user', text: 'hi' }] }))
    lastSocket().serverSend(machineEvent(1, 'machine.removed', { id: 'a', name: 'box' }))
    await settle()
    expect(byTest('conversation').exists()).toBe(false)
    expect(byTest('empty').exists()).toBe(true)
  })
})

describe('drafts (PRD-37)', () => {
  const drafts = () =>
    JSON.parse(localStorage.getItem(DRAFT_STORAGE_KEY) ?? '{}') as Record<string, string>
  const input = () => byTest('chat-input').element as HTMLTextAreaElement
  afterEach(() => {
    vi.useRealTimers()
  })

  it('keeps what is typed once typing pauses', async () => {
    await openS1()
    vi.useFakeTimers()
    await byTest('chat-input').setValue('hel')
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS - 100)
    // Typing again starts the wait again.
    await byTest('chat-input').setValue('hello')
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS - 1)
    expect(drafts()['local/S1']).toBeUndefined()
    await vi.advanceTimersByTimeAsync(1)
    expect(drafts()).toEqual({ 'local/S1': 'hello' })
  })

  it('keeps the draft on leaving a conversation and brings it back on opening it', async () => {
    await openS1()
    await byTest('chat-input').setValue('draft one')
    await showS2()
    expect(drafts()['local/S1']).toBe('draft one')
    expect(input().value).toBe('')

    await byTest('chat-input').setValue('two')
    await router.push('/sessions/S1')
    await settle()
    expect(input().value).toBe('draft one')
    expect(drafts()['local/S2']).toBe('two')
  })

  it('a field never touched here leaves a draft kept in another tab alone', async () => {
    await openS1()
    // Another tab of this browser keeps a draft of S1 meanwhile.
    localStorage.setItem(DRAFT_STORAGE_KEY, JSON.stringify({ 'local/S1': 'elsewhere' }))
    window.dispatchEvent(new Event('pagehide'))
    await showS2()
    wrapper.unmount()
    expect(drafts()['local/S1']).toBe('elsewhere')
  })

  it('keeps the draft as the page goes away', async () => {
    await openS1()
    await byTest('chat-input').setValue('bye')
    window.dispatchEvent(new Event('pagehide'))
    expect(drafts()['local/S1']).toBe('bye')
  })

  it('brings the draft back after a reload, in a new window', async () => {
    await openS1()
    vi.useFakeTimers()
    await byTest('chat-input').setValue('come back')
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS)
    vi.useRealTimers()
    wrapper.unmount()
    sessionStorage.clear()
    await openS1()
    expect(input().value).toBe('come back')
  })

  it('forgets the draft once sent, and keeps it when the send is refused', async () => {
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p1' } })
    await openS1()
    vi.useFakeTimers()
    await byTest('chat-input').setValue('go')
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS)
    expect(drafts()['local/S1']).toBe('go')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await vi.advanceTimersByTimeAsync(0)
    await settle()
    expect(input().value).toBe('')
    expect(drafts()['local/S1']).toBeUndefined()
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS)
    expect(drafts()['local/S1']).toBeUndefined()

    answer('POST /api/sessions/S1/prompts', error(409, 'CONFLICT', 'Not now.'))
    await byTest('chat-input').setValue('again')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await vi.advanceTimersByTimeAsync(0)
    await settle()
    expect(input().value).toBe('again')
    await vi.advanceTimersByTimeAsync(DRAFT_SAVE_MS)
    expect(drafts()['local/S1']).toBe('again')
  })

  it('keeps what is typed while a message is on its way', async () => {
    const sent = later()
    answer('POST /api/sessions/S1/prompts', sent.reply)
    await openS1()
    await byTest('chat-input').setValue('go')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await byTest('chat-input').setValue('and then this')
    sent.give({ status: 202, body: { queueId: 'p1' } })
    await settle()
    expect(input().value).toBe('and then this')
    expect(byTest('send').attributes('disabled')).toBeUndefined()
    expect(drafts()['local/S1']).toBe('and then this')
  })

  it('keeps it also when another conversation is shown by then', async () => {
    const sent = later()
    answer('POST /api/sessions/S1/prompts', sent.reply)
    await openS1()
    await byTest('chat-input').setValue('go')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await byTest('chat-input').setValue('go on')
    await showS2()
    sent.give({ status: 202, body: { queueId: 'p1' } })
    await settle()
    expect(input().value).toBe('')
    expect(drafts()).toEqual({ 'local/S1': 'on' })
  })

  it('a draft brought back takes the focus on a wide screen', async () => {
    localStorage.setItem(DRAFT_STORAGE_KEY, JSON.stringify({ 'local/S1': 'later' }))
    await openS1()
    expect(input().value).toBe('later')
    expect(document.activeElement).toBe(input())
  })

  it('a focus a conversation never took does not go to the next one', async () => {
    localStorage.setItem(DRAFT_STORAGE_KEY, JSON.stringify({ 'local/S1': 'later' }))
    // Ended: no field to write in, so the draft's focus is not taken here.
    await openS1(viewOf({}, { state: 'ended' }), { state: 'ended' })
    expect(byTest('chat-input').exists()).toBe(false)
    await showS2()
    expect(byTest('chat-input').exists()).toBe(true)
    expect(document.activeElement).not.toBe(input())
  })

  it('a draft brought back does not take the focus on a narrow screen', async () => {
    setScreenWidth(375)
    localStorage.setItem(DRAFT_STORAGE_KEY, JSON.stringify({ 'local/S1': 'later' }))
    await openS1()
    expect(byTest('chat-input').exists()).toBe(true)
    expect(input().value).toBe('later')
    expect(document.activeElement).not.toBe(input())
  })
})

describe('Send now (PRD-49)', () => {
  const PATH = '/api/sessions/S1/send-now'
  const P2 = { queueId: 'p2', text: 'plan B' }
  const P3 = { queueId: 'p3', text: 'and C' }
  const working = (over: Record<string, unknown> = {}) =>
    viewOf({ turnRunning: true, canSendNow: true, sendingNow: false, queued: [P2, P3], ...over })
  const buttons = () => wrapper.findAll('[data-test=send-now]')
  const button = (i = 0) => buttons()[i]!
  const el = (i = 0) => button(i).element as HTMLButtonElement
  const labels = () => buttons().map((b) => b.text())
  const disabled = () => buttons().map((b) => (b.element as HTMLButtonElement).disabled)
  const rowTexts = () =>
    wrapper.findAll('[data-item=queued]').map((r) => r.find('[data-test=item-text]').text())
  const posts = () => calls.filter((c) => c.path === PATH)
  const failure = () => byTest('send-now-error')
  const input = () => byTest('chat-input').element
  const read = (seq: number, q: { queueId: string; text: string }) =>
    ev(seq, 'user_message', { ...q, midTurn: true })
  const refused = error(424, 'AGENT_ERROR', "work didn't read it within 10 seconds")
  const failedText = "Couldn't send now: work didn't read it within 10 seconds"

  it('is on every queued message, not on a command or a deferred one', async () => {
    await openS1(
      working({
        queued: [
          { queueId: 'p1', text: 'old', deferred: true },
          P2,
          { queueId: 'p4', text: '/compact', command: { name: 'compact' } },
          P3,
        ],
      }),
    )
    const rows = wrapper.findAll('[data-item=queued]')
    expect(rows.map((r) => r.find('[data-test=send-now]').exists())).toEqual([
      false,
      true,
      false,
      true,
    ])
    expect(labels()).toEqual(['Send now', 'Send now'])
    expect(rows[0]!.find('[data-test=deferred]').text()).toBe(
      'work will read this with your next message',
    )
  })

  it.each([false, undefined])('is not there when canSendNow is %s', async (canSendNow) => {
    await openS1(working({ canSendNow }))
    expect(rowTexts()).toEqual(['plan B', 'and C'])
    expect(buttons()).toHaveLength(0)
  })

  it.each(['manual', 'auto'])('is not there while a compaction runs (%s)', async (trigger) => {
    await openS1(working())
    expect(buttons()).toHaveLength(2)
    await send(ev(6, 'compact_started', { trigger }))
    expect(buttons()).toHaveLength(0)
    await send(ev(7, 'compact_ended', { ok: true }))
    expect(buttons()).toHaveLength(2)
  })

  it('goes with the end of the conversation; the deferred message stays', async () => {
    await openS1(working({ queued: [{ ...P2, deferred: true }, P3] }))
    expect(buttons()).toHaveLength(1)
    await send(
      ev(6, 'prompt_dropped', { queueId: 'p3' }),
      ev(7, 'updated', sessionOf('S1', { state: 'ended' })),
    )
    expect(buttons()).toHaveLength(0)
    expect(rowTexts()).toEqual(['plan B'])
    expect(byTest('deferred').exists()).toBe(true)
  })

  it('makes the agent read them all: every button waits, and one request goes out', async () => {
    const sent = later()
    answer(`POST ${PATH}`, sent.reply)
    await openS1(working())
    await button(1).trigger('click')
    await settle()
    // Before the core's event too.
    expect(labels()).toEqual(['Sending…', 'Sending…'])
    expect(disabled()).toEqual([true, true])
    await button(0).trigger('click')
    await send(ev(6, 'send_now', { sending: true }))
    await button(1).trigger('click')
    await settle()
    expect(posts().map((c) => [c.method, c.body])).toEqual([['POST', '{}']])

    await send(read(7, P2), read(8, P3), ev(9, 'send_now', { sending: false }))
    sent.give({ status: 202, body: {} })
    await settle()
    expect(rowTexts()).toEqual([])
    expect(failure().exists()).toBe(false)
  })

  it('waits along when another window pressed it', async () => {
    await openS1(working())
    await send(ev(6, 'send_now', { sending: true }))
    expect(labels()).toEqual(['Sending…', 'Sending…'])
    expect(disabled()).toEqual([true, true])
    await send(ev(7, 'send_now', { sending: false }))
    expect(labels()).toEqual(['Send now', 'Send now'])
    expect(disabled()).toEqual([false, false])
  })

  it('waits from the start when it was pressed before the conversation opened', async () => {
    await openS1(working({ sendingNow: true }))
    expect(labels()).toEqual(['Sending…', 'Sending…'])
    expect(disabled()).toEqual([true, true])
  })

  it.each(['event first', 'answer first'])('says why it failed (%s)', async (order) => {
    const first = later()
    const second = later()
    answer(`POST ${PATH}`, first.reply, second.reply)
    await openS1(working())
    await button(1).trigger('click')
    await send(ev(6, 'send_now', { sending: true }))
    const ends = [
      () => send(ev(7, 'send_now', { sending: false })),
      async () => {
        first.give(refused)
        await settle()
      },
    ]
    for (const end of order === 'event first' ? ends : ends.reverse()) await end()

    const rows = wrapper.findAll('[data-item=queued]')
    expect(rows[0]!.find('[data-test=send-now-error]').exists()).toBe(false)
    const said = rows[1]!.get('[data-test=send-now-error]')
    expect(said.text()).toBe(failedText)
    expect(said.attributes('role')).toBe('alert')
    expect(rows[1]!.find('[data-test=queued]').text()).toBe('Queued')
    expect(disabled()).toEqual([false, false])

    // Again: the text goes at once.
    await button(1).trigger('click')
    await settle()
    expect(failure().exists()).toBe(false)
    expect(posts()).toHaveLength(2)
  })

  it('the failure goes once the message is read', async () => {
    answer(`POST ${PATH}`, refused)
    await openS1(working())
    await button().trigger('click')
    await settle()
    expect(failure().text()).toBe(failedText)
    await send(read(6, P3))
    expect(failure().exists()).toBe(true)
    await send(read(7, P2))
    expect(failure().exists()).toBe(false)
    // Another message with the same id, as after the core restarts, starts clean.
    await send(ev(8, 'prompt_queued', P2))
    expect(button().text()).toBe('Send now')
    expect(failure().exists()).toBe(false)
  })

  it('the failure never shows in another conversation, nor on coming back', async () => {
    const second = later()
    answer(`POST ${PATH}`, refused, second.reply)
    await openS1(working())
    sessionsState.sessions = [
      sessionOf('S1', { state: 'running' }),
      sessionOf('S2', { state: 'running' }),
    ]
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: { ...working(), session: sessionOf('S2', { state: 'running' }) },
    })
    const go = async (id: string) => {
      await router.push(`/sessions/${id}`)
      await settle()
    }
    await button().trigger('click')
    await settle()
    expect(failure().exists()).toBe(true)
    await go('S2')
    expect(labels()).toEqual(['Send now', 'Send now'])
    expect(failure().exists()).toBe(false)
    await go('S1')
    expect(failure().exists()).toBe(false)

    // Failing while the other one is shown: its buttons do not wait, and it says nothing.
    await button().trigger('click')
    await go('S2')
    expect(labels()).toEqual(['Send now', 'Send now'])
    second.give(refused)
    await settle()
    expect(posts()).toHaveLength(2)
    expect(failure().exists()).toBe(false)
  })

  describe('the focus', () => {
    /** Presses the first button with the focus on it; `meanwhile`, then its message is read. */
    async function pressAndRead(meanwhile: () => void = () => {}) {
      answer(`POST ${PATH}`, { status: 202, body: {} })
      await openS1(working({ queued: [P2] }))
      el().focus()
      await button().trigger('click')
      await send(ev(6, 'send_now', { sending: true }))
      meanwhile()
      await send(read(7, P2), ev(8, 'send_now', { sending: false }))
      expect(buttons()).toHaveLength(0)
    }

    it('goes to the field when the button had it', async () => {
      await pressAndRead()
      expect(document.activeElement).toBe(input())
    })

    it('goes to the field when the disabled button lost it to the page', async () => {
      await pressAndRead(() => {
        el().blur()
        expect(document.activeElement).toBe(document.body)
      })
      expect(document.activeElement).toBe(input())
    })

    it('stays where the user put it', async () => {
      const more = () => byTest('more').element as HTMLElement
      await pressAndRead(() => more().focus())
      expect(document.activeElement).toBe(more())
    })

    it('stays when the button never had it', async () => {
      await openS1(working({ queued: [P2] }))
      ;(document.activeElement as HTMLElement).blur()
      await send(read(6, P2))
      expect(document.activeElement).toBe(document.body)
    })

    it('stays when the user had left the button', async () => {
      await openS1(working({ queued: [P2] }))
      el().focus()
      el().blur()
      await send(read(6, P2))
      expect(document.activeElement).toBe(document.body)
    })

    it('does not go to the field on a touch device', async () => {
      setTouchPrimary(true)
      await pressAndRead()
      expect(document.activeElement).not.toBe(input())
    })
  })

  it('stays beside a question the agent waits on', async () => {
    await openS1(
      working({
        pending: [
          {
            requestId: 'g1-r1',
            kind: 'question',
            title: 'Which plan?',
            body: null,
            options: [],
            questions: [
              { id: 'q1', text: 'Which plan?', options: [{ id: 'a', label: 'A' }], multi: false },
            ],
          },
        ],
      }),
    )
    expect(byTest('request').exists()).toBe(true)
    expect(labels()).toEqual(['Send now', 'Send now'])
  })
})
