import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Session } from '../src/api'
import { resetSession } from '../src/session'
import { resetSessions, sessionsState } from '../src/sessions'
import {
  answer,
  button,
  calls,
  error,
  lastSocket,
  later,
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
  sessionsState.tabs = []
})

const agentOf = (id = 'A1', over: Record<string, unknown> = {}) => ({
  id,
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
  ...over,
})

/** Signed in, with one agent and these sessions on the list. */
function signedInWith(...sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agentOf()] } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

/** Like reloading the page: the app forgets everything it held. */
function reload() {
  wrapper.unmount()
  resetSession()
  resetSessions()
}

const sidebar = () => wrapper.find('aside')
const tabTitles = () => wrapper.findAll('[data-test=tab-title]').map((t) => t.text())

describe('new session', () => {
  const agentsReply = {
    status: 200,
    body: {
      agents: [
        agentOf('A1'),
        agentOf('A2', { name: 'off', status: 'not_signed_in' }),
        agentOf('A3', { name: 'gone', status: 'cli_not_found' }),
      ],
    },
  }

  async function openDialog(...sessions: Session[]) {
    signedInWith(...sessions)
    answer('GET /api/agents', agentsReply)
    await open('/agents')
    await sidebar().find('[data-test=new-session]').trigger('click')
    await settle()
    return wrapper.find('[role=dialog]')
  }

  it('new session dialog', async () => {
    // A button at the top, and one in the empty state.
    signedInWith()
    await open('/agents')
    expect(sidebar().find('[data-test=new-session]').text()).toBe('New session')
    const none = sidebar().find('[data-test=no-sessions]')
    expect(none.findAll('button').map((b) => b.text())).toEqual([
      'Add existing session',
      'New session',
    ])
    await none.findAll('button')[1]!.trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog] h2').text()).toBe('New session')
    await button('Cancel').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    reload()

    const dialog = await openDialog(sessionOf('S1'))
    expect(dialog.find('h2').text()).toBe('New session')
    expect(dialog.find('#new-session-agent-label').text()).toBe('Agent')
    expect(dialog.find('label[for=new-session-folder]').text()).toBe('Working folder')
    expect(dialog.find('#new-session-folder').attributes('placeholder')).toBe('Absolute path')
    expect(dialog.find('label[for=new-session-text]').text()).toBe('First message')
    expect(wrapper.find('#new-session-agent').text()).toContain('work')
    await wrapper.find('#new-session-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const options = wrapper.findAll('[role=option]')
    expect(options.map((o) => o.text())).toEqual([
      'work',
      'off (Not signed in)',
      'gone (CLI not found)',
    ])
    expect(options.map((o) => o.attributes('aria-disabled'))).toEqual([undefined, 'true', 'true'])
    await wrapper.find('[role=listbox]').trigger('keydown', { key: 'Escape' })
    await settle()

    // Start only with a first message that is more than white space.
    const start = () => wrapper.find('[data-test=start-session]')
    expect(start().text()).toBe('Start')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('#new-session-text').setValue('  \n ')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('#new-session-text').setValue(' hi ')
    expect(start().attributes('disabled')).toBeUndefined()
    reload()

    // No agent can be used: say so, with the way to the agent page.
    signedInWith()
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A2', { name: 'off', status: 'not_signed_in' })] },
    })
    await open('/agents')
    await sidebar().find('[data-test=new-session]').trigger('click')
    await settle()
    const empty = wrapper.find('[data-test=no-available-agents]')
    expect(empty.text()).toContain('No available agents.')
    expect(empty.find('a').attributes('href')).toBe('/agents')
    expect(empty.find('a').text()).toBe('Agents')
    expect(wrapper.find('[data-test=start-session]').exists()).toBe(false)
  })

  it('new session start and failure', async () => {
    answer(
      'POST /api/sessions',
      error(400, 'CWD_NOT_FOUND', "D:\\nope doesn't exist or isn't a folder."),
      error(502, 'AGENT_START_FAILED', 'claude exited: boom'),
      'pending',
    )
    await openDialog(sessionOf('S1'))
    await wrapper.find('#new-session-folder').setValue('D:\\nope')
    await wrapper.find('#new-session-text').setValue('hello\nthere')
    const start = () => wrapper.find('[data-test=start-session]')
    const failed = () => wrapper.find('[data-test=start-error]').text()

    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(failed()).toBe("Couldn't start: D:\\nope doesn't exist or isn't a folder.")
    const post = calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')
    expect(JSON.parse(post[0]!.body!)).toEqual({
      agentId: 'A1',
      cwd: 'D:\\nope',
      text: 'hello\nthere',
    })
    // What was typed stays.
    expect(wrapper.find('#new-session-agent').text()).toContain('work')
    expect((wrapper.find('#new-session-folder').element as HTMLInputElement).value).toBe('D:\\nope')
    expect((wrapper.find('#new-session-text').element as HTMLTextAreaElement).value).toBe(
      'hello\nthere',
    )

    await start().trigger('click')
    await settle()
    expect(failed()).toBe("Couldn't start: claude exited: boom")

    // Waiting for the core: disabled, so it is not sent twice.
    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(start().text()).toBe('Starting…')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')).toHaveLength(3)
    reload()

    // Started: on the list, opened in a tab.
    answer(
      'POST /api/sessions',
      { status: 201, body: sessionOf('S9', { title: 'hello', state: 'running', updatedAt: 1 }) },
    )
    answer('GET /api/sessions/S9/items', 'pending')
    await openDialog(sessionOf('S1'))
    await wrapper.find('#new-session-folder').setValue('/w')
    await wrapper.find('#new-session-text').setValue('hello')
    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(
      sidebar()
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['hello', 'Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
    expect(tabTitles()).toEqual(['hello'])
  })
})

describe('sidebar', () => {
  it('sidebar marks waiting and ended sessions', async () => {
    signedInWith(
      sessionOf('S1', { state: 'running' }),
      sessionOf('S2', { state: 'waiting' }),
      sessionOf('S3', { state: 'ended' }),
    )
    await open('/agents')
    const rows = sidebar().findAll('[data-test=session]')
    expect(rows.map((r) => r.find('[data-test=session-waiting]').exists())).toEqual([
      false,
      true,
      false,
    ])
    expect(rows[1]!.find('[data-test=session-waiting]').text()).toBe('Waiting')
    expect(rows.map((r) => r.attributes('data-state') === 'ended')).toEqual([false, false, true])
  })
})

const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }

/** An event of session `id`. */
const ev = (seq: number, type: string, data: unknown = {}, id = 'S1') => ({
  machine: 'local',
  seq,
  type: `session.${type}`,
  session: id,
  data,
})

/** What `GET /api/sessions/S1/items` answers for a running session. */
const liveView = (over: Record<string, unknown> = {}, session: Partial<Session> = {}) => ({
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

/** Signed in, S1 running and open, the events connected. */
async function openLive(view: unknown = liveView(), session: Partial<Session> = {}) {
  signedInWith(sessionOf('S1', { state: 'running', ...session }), sessionOf('S2'))
  answer('GET /api/sessions/S1/items', view === 'pending' ? 'pending' : { status: 200, body: view })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend(hello)
  await settle()
}

async function send(...events: unknown[]) {
  for (const e of events) lastSocket().serverSend(e)
  await settle()
}

const shown = () =>
  wrapper.findAll('[data-test=item]').map((i) => {
    const kind = i.attributes('data-item')
    if (kind === 'tool') {
      const status = i.find('[data-test=tool-status]')
      return `tool:${i.find('[data-test=tool-title]').text()}:${status.exists() ? status.text() : ''}`
    }
    if (kind === 'request') {
      return `request:${i.find('[data-test=request-title]').text()}:${i.findAll('span').at(-1)!.text()}`
    }
    if (kind === 'notice') return `notice:${i.text()}`
    const marks = ['not-sent', 'queued']
      .map((m) => i.find(`[data-test=${m}]`))
      .filter((m) => m.exists())
      .map((m) => `:${m.text()}`)
      .join('')
    return `${kind}:${i.find('[data-test=item-text]').text()}${marks}`
  })

describe('a live session', () => {
  it('live items follow events', async () => {
    const items = later()
    await openLive('pending')
    answer('GET /api/sessions/S1/items', items.reply)
    // Opened again so that the snapshot is the one this test answers.
    await router.push('/agents')
    await settle()
    await router.push('/sessions/S1')
    await settle()
    expect(wrapper.find('[data-test=items-loading]').exists()).toBe(true)

    // Before the snapshot: kept, and only those after its seq count.
    await send(
      ev(4, 'text', { messageId: 'm0', delta: 'old' }),
      ev(5, 'turn_started'),
      ev(6, 'text', { messageId: 'm1', delta: 'Hel' }),
      ev(7, 'text', { messageId: 'm1', delta: 'lo' }),
      ev(8, 'tool_call', { toolCallId: 't1', title: 'Read <b>a</b>' }),
      ev(9, 'text', { messageId: 'm1', delta: 'More' }),
      ev(10, 'text', { messageId: 'm9', delta: 'elsewhere' }, 'S2'),
    )
    items.give({ status: 200, body: liveView({ items: [{ type: 'user', text: 'hi' }] }) })
    await settle()
    expect(shown()).toEqual(['user:hi', 'assistant:Hello', 'tool:Read <b>a</b>:', 'assistant:More'])
    expect(wrapper.find('[data-test=items] b').exists()).toBe(false)
    expect(wrapper.find('[data-test=stop]').exists()).toBe(false)

    // After: applied as they come; again an old one changes nothing.
    await send(ev(11, 'tool_result', { toolCallId: 't1', ok: true }))
    expect(shown()[2]).toBe('tool:Read <b>a</b>:Done')
    await send(
      ev(9, 'text', { messageId: 'm1', delta: 'dup' }),
      ev(12, 'text', { messageId: 'm1', delta: '!' }),
      ev(13, 'tool_call', { toolCallId: 't2', title: 'Run' }),
      ev(14, 'tool_result', { toolCallId: 't2', ok: false }),
      ev(15, 'text', { messageId: 'm2', delta: 'x' }, 'S2'),
    )
    expect(shown()).toEqual([
      'user:hi',
      'assistant:Hello',
      'tool:Read <b>a</b>:Done',
      'assistant:More!',
      'tool:Run:Failed',
    ])
  })

  it('input sends on enter', async () => {
    answer(
      'POST /api/sessions/S1/prompts',
      { status: 202, body: { queueId: 'p1' } },
      error(409, 'SESSION_ENDED', 'This session has ended.'),
    )
    await openLive()
    const input = wrapper.find('[data-test=chat-input]')
    const sendButton = () => wrapper.find('[data-test=send]')
    const posts = () => calls.filter((c) => c.path === '/api/sessions/S1/prompts')
    expect(sendButton().text()).toBe('Send')
    expect(sendButton().attributes('disabled')).toBeDefined()
    await input.setValue('  \n')
    expect(sendButton().attributes('disabled')).toBeDefined()
    await input.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(posts()).toHaveLength(0)

    // Shift+Enter is a new line, not a send.
    await input.setValue(' two\nlines ')
    await input.trigger('keydown', { key: 'Enter', shiftKey: true })
    await settle()
    expect(posts()).toHaveLength(0)
    await input.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(posts()).toHaveLength(1)
    expect(posts()[0]!.method).toBe('POST')
    expect(JSON.parse(posts()[0]!.body!)).toEqual({ text: ' two\nlines ' })
    expect((input.element as HTMLTextAreaElement).value).toBe('')

    // Refused: what was typed stays.
    await input.setValue('again')
    await sendButton().trigger('click')
    await settle()
    expect(posts()).toHaveLength(2)
    expect((input.element as HTMLTextAreaElement).value).toBe('again')
    expect(wrapper.find('[data-test=send-error]').text()).toBe('This session has ended.')
  })

  it('queued and not sent prompts', async () => {
    await openLive(
      liveView({
        items: [{ type: 'user', text: 'lost', sent: false }, { type: 'user', text: 'fine' }],
        queued: [{ queueId: 'p3', text: 'later' }],
        turnRunning: true,
      }),
    )
    expect(shown()).toEqual(['user:lost:Not sent', 'user:fine', 'queued:later:Queued'])

    await send(ev(6, 'prompt_queued', { queueId: 'p4', text: 'more' }))
    expect(shown()).toEqual([
      'user:lost:Not sent',
      'user:fine',
      'queued:later:Queued',
      'queued:more:Queued',
    ])
    // The same one twice is shown once.
    await send(ev(7, 'prompt_queued', { queueId: 'p4', text: 'more' }))
    expect(shown()).toHaveLength(4)

    await send(
      ev(8, 'turn_ended', { reason: 'done' }),
      ev(9, 'user_message', { queueId: 'p3', text: 'later' }),
    )
    expect(shown()).toEqual(['user:lost:Not sent', 'user:fine', 'user:later', 'queued:more:Queued'])

    await send(ev(10, 'prompt_dropped', { queueId: 'p4' }))
    expect(shown()).toEqual(['user:lost:Not sent', 'user:fine', 'user:later', 'user:more:Not sent'])
  })

  describe('with fake timers', () => {
    afterEach(() => {
      vi.useRealTimers()
    })

    it('stop and stopping', async () => {
      // Taken by the agent, yet the turn goes on until it ends.
      const ok = { status: 202, body: {} }
      answer('POST /api/sessions/S1/interrupt', ok, ok, ok, error(502, 'AGENT_ERROR', 'busy'), ok)
      await openLive(liveView({ turnRunning: true }))
      vi.useFakeTimers()
      const stop = () => wrapper.find('[data-test=stop]')
      const tick = (ms: number) => vi.advanceTimersByTimeAsync(ms)
      const interrupts = () => calls.filter((c) => c.path === '/api/sessions/S1/interrupt')
      expect(stop().text()).toBe('Stop')

      await stop().trigger('click')
      await tick(0)
      expect(interrupts()).toHaveLength(1)
      expect(interrupts()[0]!.method).toBe('POST')
      expect(JSON.parse(interrupts()[0]!.body!)).toEqual({})
      expect(stop().text()).toBe('Stopping…')
      expect(stop().attributes('disabled')).toBeDefined()
      // The turn ended: no Stop.
      lastSocket().serverSend(ev(6, 'turn_ended', { reason: 'done' }))
      await tick(0)
      expect(stop().exists()).toBe(false)

      // No end of the turn within 10 seconds: Stop can be pressed again.
      lastSocket().serverSend(ev(7, 'turn_started'))
      await tick(0)
      await stop().trigger('click')
      await tick(9_999)
      expect(stop().text()).toBe('Stopping…')
      await tick(1)
      expect(stop().text()).toBe('Stop')
      expect(stop().attributes('disabled')).toBeUndefined()
      // Pressed again: counted from then.
      await stop().trigger('click')
      await tick(9_999)
      expect(stop().text()).toBe('Stopping…')
      await tick(1)
      expect(stop().text()).toBe('Stop')

      // The agent refused: Stop at once, and why.
      await stop().trigger('click')
      await tick(0)
      expect(stop().text()).toBe('Stop')
      expect(stop().attributes('disabled')).toBeUndefined()
      expect(wrapper.find('[data-test=stop-error]').text()).toBe("Couldn't stop: busy")
      await stop().trigger('click')
      await tick(0)
      expect(wrapper.find('[data-test=stop-error]').exists()).toBe(false)
      expect(interrupts()).toHaveLength(5)

      // How the turn ended shows in the conversation.
      lastSocket().serverSend(ev(8, 'turn_ended', { reason: 'interrupted' }))
      await tick(0)
      expect(stop().exists()).toBe(false)
      lastSocket().serverSend(ev(9, 'turn_started'))
      lastSocket().serverSend(ev(10, 'turn_ended', { reason: 'error', message: 'boom' }))
      await tick(0)
      expect(shown()).toEqual(['notice:Interrupted', 'notice:Error: boom'])
    })
  })

  it('request cards', async () => {
    answer(
      'POST /api/sessions/S1/requests/g1-r1',
      error(409, 'ALREADY_ANSWERED', 'Already answered.'),
    )
    answer('POST /api/sessions/S1/requests/g1-r2', error(400, 'BAD_ANSWER', 'Not an option.'))
    await openLive(liveView({ turnRunning: true }))
    await send(
      ev(6, 'request', {
        requestId: 'g1-r1',
        kind: 'permission',
        title: 'Run <b>ls</b>',
        body: null,
        options: [
          { id: 'allow', label: 'Allow' },
          { id: 'deny', label: 'Deny <i>this</i>' },
        ],
      }),
    )
    const cards = () => wrapper.findAll('[data-test=request]')
    expect(cards()).toHaveLength(1)
    expect(cards()[0]!.find('[data-test=request-title]').text()).toBe('Run <b>ls</b>')
    const options = cards()[0]!.findAll('[data-test=request-option]')
    expect(options.map((o) => o.text())).toEqual(['Allow', 'Deny <i>this</i>'])
    expect(wrapper.find('[data-test=request] b').exists()).toBe(false)

    // Answered in another window first: no error here; the events tell.
    await options[0]!.trigger('click')
    await settle()
    const post = calls.filter((c) => c.path === '/api/sessions/S1/requests/g1-r1')
    expect(post).toHaveLength(1)
    expect(post[0]!.method).toBe('POST')
    expect(JSON.parse(post[0]!.body!)).toEqual({ optionId: 'allow' })
    expect(wrapper.find('[data-test=request-error]').exists()).toBe(false)
    await send(ev(7, 'request_closed', { requestId: 'g1-r1', outcome: 'answered', label: 'Allow' }))
    expect(cards()).toHaveLength(0)
    expect(shown()).toEqual(['request:Run <b>ls</b>:Allow'])

    // A plan: its text as text; another error is shown; cancelled.
    await send(
      ev(8, 'request', {
        requestId: 'g1-r2',
        kind: 'plan',
        title: 'Plan',
        body: 'Step <b>one</b>\nStep two',
        options: [{ id: 'go', label: 'Go' }],
      }),
    )
    expect(wrapper.find('[data-test=request-body]').text()).toBe('Step <b>one</b>\nStep two')
    expect(wrapper.find('[data-test=request-body] b').exists()).toBe(false)
    await cards()[0]!.find('[data-test=request-option]').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=request-error]').text()).toBe('Not an option.')
    await send(ev(9, 'request_closed', { requestId: 'g1-r2', outcome: 'cancelled', label: null }))
    expect(cards()).toHaveLength(0)
    expect(shown()).toEqual(['request:Run <b>ls</b>:Allow', 'request:Plan:Cancelled'])
  })

  it('question cards need every answer', async () => {
    answer('POST /api/sessions/S1/requests/g2-q1', { status: 204 })
    await openLive(
      liveView({
        turnRunning: true,
        pending: [
          {
            requestId: 'g2-q1',
            kind: 'question',
            title: 'Questions',
            body: null,
            options: [],
            questions: [
              {
                id: '0',
                text: 'Which one?',
                multi: false,
                options: [
                  { id: '0', label: 'A' },
                  { id: '1', label: 'B' },
                ],
              },
              {
                id: '1',
                text: 'Which ones?',
                multi: true,
                options: [
                  { id: '0', label: 'X' },
                  { id: '1', label: 'Y' },
                  { id: '2', label: 'Z' },
                ],
              },
            ],
          },
        ],
      }),
    )
    const questions = wrapper.findAll('[data-test=question]')
    expect(questions.map((q) => q.find('[data-test=question-text]').text())).toEqual([
      'Which one?',
      'Which ones?',
    ])
    const first = questions[0]!.findAll('[data-test=question-option]')
    const second = questions[1]!.findAll('[data-test=question-option]')
    expect(first.map((o) => o.attributes('type'))).toEqual(['radio', 'radio'])
    expect(second.map((o) => o.attributes('type'))).toEqual(['checkbox', 'checkbox', 'checkbox'])
    const submit = () => wrapper.find('[data-test=submit-answer]')
    expect(submit().text()).toBe('Submit')
    expect(submit().attributes('disabled')).toBeDefined()

    await first[0]!.setValue(true)
    await first[1]!.setValue(true)
    expect(submit().attributes('disabled')).toBeDefined()
    await second[2]!.setValue(true)
    await second[1]!.setValue(true)
    await second[1]!.setValue(false)
    await second[0]!.setValue(true)
    expect(submit().attributes('disabled')).toBeUndefined()
    await submit().trigger('click')
    await settle()
    const post = calls.filter((c) => c.path === '/api/sessions/S1/requests/g2-q1')
    expect(post).toHaveLength(1)
    expect(JSON.parse(post[0]!.body!)).toEqual({ answers: { '0': ['1'], '1': ['0', '2'] } })
  })

  it('model and mode menus', async () => {
    const switched = later()
    answer(
      'PUT /api/sessions/S1/model',
      switched.reply,
      error(502, 'AGENT_REJECTED', 'no'),
    )
    await openLive(
      liveView({
        models: [
          { id: 'm1', name: 'Small' },
          { id: 'm2', name: 'Big' },
        ],
        model: 'm1',
        modes: [],
        mode: null,
      }),
    )
    const modelMenu = () => wrapper.find('[data-test=model-menu]')
    expect(modelMenu().find('#session-model-label').text()).toBe('Model')
    expect(wrapper.find('#session-model').text()).toContain('Small')
    expect(wrapper.find('[data-test=mode-menu]').exists()).toBe(false)

    async function pick(menu: string, i: number) {
      await wrapper.find(menu).trigger('keydown', { key: 'ArrowDown' })
      await settle()
      expect(wrapper.findAll('[role=option]').map((o) => o.text())).toBeTruthy()
      await wrapper.findAll('[role=option]')[i]!.trigger('mousedown')
      await settle()
    }

    // The old value until the agent switched.
    await pick('#session-model', 1)
    const put = calls.filter((c) => c.path === '/api/sessions/S1/model')
    expect(put).toHaveLength(1)
    expect(put[0]!.method).toBe('PUT')
    expect(JSON.parse(put[0]!.body!)).toEqual({ model: 'm2' })
    expect(wrapper.find('#session-model').text()).toContain('Small')
    switched.give({ status: 200, body: { model: 'm2' } })
    await settle()
    expect(wrapper.find('#session-model').text()).toContain('Big')

    // Refused: back to what it was, and why.
    await pick('#session-model', 0)
    expect(wrapper.find('#session-model').text()).toContain('Big')
    expect(modelMenu().find('[data-test=switch-error]').text()).toBe("Couldn't switch: no")

    // Switched in another window.
    await send(ev(6, 'model_changed', { model: 'm1' }))
    expect(wrapper.find('#session-model').text()).toContain('Small')

    // The lists may come later (the agent got ready).
    await send(
      ev(7, 'state', {
        state: 'running',
        models: [{ id: 'm1', name: 'Small' }],
        model: 'm1',
        modes: [
          { id: 'default', name: 'Ask' },
          { id: 'plan', name: 'Plan' },
        ],
        mode: 'default',
      }),
    )
    expect(wrapper.find('[data-test=mode-menu] #session-mode-label').text()).toBe('Mode')
    expect(wrapper.find('#session-mode').text()).toContain('Ask')
    await send(ev(8, 'mode_changed', { mode: 'plan' }))
    expect(wrapper.find('#session-mode').text()).toContain('Plan')
    await send(ev(9, 'state', { state: 'running', models: null, model: null, modes: [], mode: null }))
    expect(wrapper.find('[data-test=model-menu]').exists()).toBe(false)
    expect(wrapper.find('[data-test=mode-menu]').exists()).toBe(false)
  })
})
