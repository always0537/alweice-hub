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

describe('new conversation', () => {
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
    await open('/')
    await sidebar().find('[data-test=new-session]').trigger('click')
    await settle()
    return wrapper.find('[role=dialog]')
  }

  /** Types in the folder field without leaving it (leaving it lists earlier conversations). */
  async function typeFolder(path: string) {
    const folder = wrapper.find<HTMLInputElement>('#new-conversation-folder')
    folder.element.value = path
    await folder.trigger('input')
  }

  it('new conversation dialog', async () => {
    // A button at the top of the sidebar, and one in the empty state.
    signedInWith()
    await open('/')
    expect(sidebar().find('[data-test=new-session]').attributes('aria-label')).toBe('New conversation')
    const action = wrapper.find('[data-test=empty-action]')
    expect(action.text()).toBe('New conversation')
    await action.trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog] h2').text()).toBe('New conversation')
    await button('Cancel').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    reload()

    const dialog = await openDialog(sessionOf('S1'))
    expect(dialog.find('h2').text()).toBe('New conversation')
    expect(dialog.find('#new-conversation-agent-label').text()).toBe('Agent')
    expect(dialog.find('label[for=new-conversation-folder]').text()).toBe('Working folder')
    expect(dialog.find('#new-conversation-folder').attributes('placeholder')).toBe('Absolute path')
    expect(dialog.find('label[for=new-conversation-text]').text()).toBe('First message')
    expect(wrapper.find('#new-conversation-agent').text()).toContain('work')
    await wrapper.find('#new-conversation-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const options = wrapper.findAll('#new-conversation-agent-list [role=option]')
    expect(options.map((o) => o.text())).toEqual([
      'work',
      'off (Not signed in)',
      'gone (CLI not found)',
    ])
    expect(options.map((o) => o.attributes('aria-disabled'))).toEqual([undefined, 'true', 'true'])
    await wrapper.find('#new-conversation-agent-list').trigger('keydown', { key: 'Escape' })
    await settle()

    // Start only with a first message that is more than white space.
    const start = () => wrapper.find('[data-test=start-conversation]')
    expect(start().text()).toBe('Start conversation')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('#new-conversation-text').setValue('  \n ')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('#new-conversation-text').setValue(' hi ')
    expect(start().attributes('disabled')).toBeUndefined()
    reload()

    // No agent can be used: say so, with the way to Agent settings.
    signedInWith()
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A2', { name: 'off', status: 'not_signed_in' })] },
    })
    await open('/')
    await sidebar().find('[data-test=new-session]').trigger('click')
    await settle()
    const empty = wrapper.find('[data-test=no-available-agents]')
    expect(empty.text()).toContain('No available agents.')
    expect(empty.find('button').text()).toBe('Agent settings')
    expect(wrapper.find('[data-test=start-conversation]').exists()).toBe(false)
  })

  it('new conversation start and failure', async () => {
    answer(
      'POST /api/sessions',
      error(400, 'CWD_NOT_FOUND', "D:\\nope doesn't exist or isn't a folder."),
      error(502, 'AGENT_START_FAILED', 'claude exited: boom'),
      'pending',
    )
    await openDialog(sessionOf('S1'))
    await typeFolder('D:\\nope')
    await wrapper.find('#new-conversation-text').setValue('hello\nthere')
    const start = () => wrapper.find('[data-test=start-conversation]')
    const failed = () => wrapper.find('[data-test=start-error]').text()
    const form = () => wrapper.find('[data-test=new-conversation-form]')

    await form().trigger('submit')
    await settle()
    expect(failed()).toBe("Couldn't start the conversation: D:\\nope doesn't exist or isn't a folder.")
    const post = calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')
    expect(JSON.parse(post[0]!.body!)).toEqual({
      agentId: 'A1',
      cwd: 'D:\\nope',
      text: 'hello\nthere',
    })
    // What was typed stays.
    expect(wrapper.find('#new-conversation-agent').text()).toContain('work')
    expect((wrapper.find('#new-conversation-folder').element as HTMLInputElement).value).toBe(
      'D:\\nope',
    )
    expect((wrapper.find('#new-conversation-text').element as HTMLTextAreaElement).value).toBe(
      'hello\nthere',
    )

    await form().trigger('submit')
    await settle()
    expect(failed()).toBe("Couldn't start the conversation: claude exited: boom")

    // Waiting for the core: disabled, so it is not sent twice.
    await form().trigger('submit')
    await settle()
    expect(start().text()).toBe('Starting…')
    expect(start().attributes('disabled')).toBeDefined()
    await form().trigger('submit')
    await settle()
    expect(calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')).toHaveLength(3)
    reload()

    // Started: on the list, and shown.
    answer(
      'POST /api/sessions',
      { status: 201, body: sessionOf('S9', { title: 'hello', state: 'running', updatedAt: 1 }) },
    )
    answer('GET /api/sessions/S9/items', 'pending')
    await openDialog(sessionOf('S1'))
    await typeFolder('/w')
    await wrapper.find('#new-conversation-text').setValue('hello')
    await form().trigger('submit')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(
      sidebar()
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['hello', 'Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
    expect(wrapper.find('[data-test=narrow-title]').text()).toBe('hello')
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
    expect(rows.map((r) => r.attributes('data-status'))).toEqual(['ended', 'waiting', 'idle'])
    expect(rows[1]!.find('[role=img]').attributes('aria-label')).toBe('Needs you')
    expect(rows.map((r) => r.attributes('data-state') === 'ended')).toEqual([true, false, false])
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
      // The card's state (running, done, failed), and the word it shows (only Failed).
      const status = i.find('[data-test=tool-status]')
      const state = i.find('[data-test=tool]').attributes('data-state')
      return `tool:${i.find('[data-test=tool-title]').text()}:${state}${status.exists() ? `:${status.text()}` : ''}`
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
    expect(shown()).toEqual(['user:hi', 'assistant:Hello', 'tool:Read <b>a</b>:running', 'assistant:More'])
    expect(wrapper.find('[data-test=items] b').exists()).toBe(false)
    expect(wrapper.find('[data-test=stop]').exists()).toBe(false)

    // After: applied as they come; again an old one changes nothing.
    await send(ev(11, 'tool_result', { toolCallId: 't1', ok: true }))
    expect(shown()[2]).toBe('tool:Read <b>a</b>:done')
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
      'tool:Read <b>a</b>:done',
      'assistant:More!',
      'tool:Run:failed:Failed',
    ])
  })

  it('the answer being written shows a cursor', async () => {
    await openLive()
    const streaming = () => wrapper.findAll('[data-test=items] .is-streaming')
    await send(ev(6, 'turn_started'), ev(7, 'text', { messageId: 'm1', delta: '**Hel**' }))
    expect(streaming()).toHaveLength(1)
    expect(streaming()[0]!.find('strong').text()).toBe('Hel')
    // Only the last entry is still being written.
    await send(ev(8, 'tool_call', { toolCallId: 't1', title: 'Run', kind: 'execute' }))
    expect(streaming()).toHaveLength(0)
    await send(ev(9, 'text', { messageId: 'm2', delta: 'lo' }))
    expect(streaming()).toHaveLength(1)
    await send(ev(10, 'turn_ended', { reason: 'done' }))
    expect(streaming()).toHaveLength(0)
    expect(wrapper.findAll('[data-item=assistant]')).toHaveLength(2)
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
    expect(sendButton().attributes('aria-label')).toBe('Send')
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
      expect(stop().attributes('aria-label')).toBe('Stop')

      await stop().trigger('click')
      await tick(0)
      expect(interrupts()).toHaveLength(1)
      expect(interrupts()[0]!.method).toBe('POST')
      expect(JSON.parse(interrupts()[0]!.body!)).toEqual({})
      expect(stop().attributes('aria-label')).toBe('Stopping…')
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
      expect(stop().attributes('aria-label')).toBe('Stopping…')
      await tick(1)
      expect(stop().attributes('aria-label')).toBe('Stop')
      expect(stop().attributes('disabled')).toBeUndefined()
      // Pressed again: counted from then.
      await stop().trigger('click')
      await tick(9_999)
      expect(stop().attributes('aria-label')).toBe('Stopping…')
      await tick(1)
      expect(stop().attributes('aria-label')).toBe('Stop')

      // The agent refused: Stop at once, and why.
      await stop().trigger('click')
      await tick(0)
      expect(stop().attributes('aria-label')).toBe('Stop')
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
      expect(shown()).toEqual(['notice:Interrupted.', 'notice:This turn failed: boom'])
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

    // A plan: its text as Markdown, HTML in it as text; another error is shown; cancelled.
    await send(
      ev(8, 'request', {
        requestId: 'g1-r2',
        kind: 'plan',
        title: 'Plan',
        body: 'Step <b>one</b>\nStep two',
        options: [{ id: 'go', label: 'Go' }],
      }),
    )
    expect(wrapper.find('[data-test=request-body] .md p').text()).toBe('Step <b>one</b>\nStep two')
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
    expect(submit().text()).toBe('Send answers')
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
    expect(wrapper.find('#session-model-label').text()).toBe('Model')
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
    expect(modelMenu().exists()).toBe(true)
    expect(wrapper.find('[data-test=switch-error]').text()).toBe(
      "The agent didn't accept this setting: no",
    )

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
    expect(wrapper.find('[data-test=mode-menu]').exists()).toBe(true)
    expect(wrapper.find('#session-mode-label').text()).toBe('Permission mode')
    expect(wrapper.find('#session-mode').text()).toContain('Ask')
    await send(ev(8, 'mode_changed', { mode: 'plan' }))
    expect(wrapper.find('#session-mode').text()).toContain('Plan')
    await send(ev(9, 'state', { state: 'running', models: null, model: null, modes: [], mode: null }))
    expect(wrapper.find('[data-test=model-menu]').exists()).toBe(false)
    expect(wrapper.find('[data-test=mode-menu]').exists()).toBe(false)
  })
})

describe('ending and resuming', () => {
  const ended = (over: Partial<Session> = {}) => sessionOf('S1', { state: 'ended', ...over })

  it('end, resume and ended notice', async () => {
    answer('POST /api/sessions/S1/end', { status: 202, body: {} })
    await openLive(
      liveView({
        turnRunning: true,
        models: [{ id: 'm1', name: 'Small' }],
        model: 'm1',
      }),
    )
    const end = () => wrapper.find('[data-test=end-session]')
    const resume = () => wrapper.find('[data-test=resume]')
    expect(end().text()).toBe('End')
    expect(resume().exists()).toBe(false)
    await end().trigger('click')
    await settle()
    const posted = calls.filter((c) => c.path === '/api/sessions/S1/end')
    expect(posted).toHaveLength(1)
    expect(posted[0]!.method).toBe('POST')
    expect(JSON.parse(posted[0]!.body!)).toEqual({})

    // Ended: no field, Stop, menus or End; below the conversation the ended bar with Resume.
    await send(ev(6, 'updated', ended()))
    for (const gone of ['chat-input', 'send', 'stop', 'model-menu', 'end-session', 'exited']) {
      expect(wrapper.find(`[data-test=${gone}]`).exists()).toBe(false)
    }
    expect(resume().attributes('aria-label')).toBe('Resume conversation')
    expect(resume().attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-test=ended-text]').text()).toBe('This conversation has ended.')
    expect(wrapper.text()).not.toContain('Session ended.')

    // Ended by itself: why, above Resume.
    await send(ev(7, 'updated', ended({ exitReason: 'exit code 1: boom' })))
    expect(wrapper.find('[data-test=exited]').text()).toBe('work exited: exit code 1: boom')

    // Resuming, then running again: its content is read again.
    const resumed = later()
    answer(
      'POST /api/sessions/S1/resume',
      resumed.reply,
      error(409, 'CWD_NOT_FOUND', "/w doesn't exist or isn't a folder."),
      { status: 200, body: sessionOf('S1', { state: 'running' }) },
    )
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: liveView({ items: [{ type: 'user', text: 'before' }], seq: 20 }),
    })
    const reads = () => calls.filter((c) => c.path === '/api/sessions/S1/items').length
    const readsBefore = reads()
    await resume().trigger('click')
    await settle()
    expect(wrapper.find('[data-test=resuming]').text()).toBe(
      'Resuming… reading the conversation and starting work',
    )
    expect(resume().attributes('disabled')).toBeDefined()
    const posts = () => calls.filter((c) => c.path === '/api/sessions/S1/resume')
    expect(posts()[0]!.method).toBe('POST')
    expect(JSON.parse(posts()[0]!.body!)).toEqual({})
    resumed.give({ status: 200, body: sessionOf('S1', { state: 'running' }) })
    await settle()
    expect(reads()).toBe(readsBefore + 1)
    expect(wrapper.find('[data-test=chat-input]').exists()).toBe(true)
    expect(wrapper.find('[data-test=end-session]').exists()).toBe(true)
    expect(shown()).toEqual(['user:before'])

    // Refused: why, and Retry asks again.
    await send(ev(21, 'updated', ended()))
    await resume().trigger('click')
    await settle()
    expect(wrapper.find('[data-test=resume-error]').text()).toContain(
      "Couldn't resume: /w doesn't exist or isn't a folder.",
    )
    await wrapper.find('[data-test=resume-retry]').trigger('click')
    await settle()
    expect(posts()).toHaveLength(3)
    expect(wrapper.find('[data-test=chat-input]').exists()).toBe(true)
  })

  it('resume cannot be pressed when it would not work', async () => {
    // The agent is not signed in: its status and what to do.
    const off = ended({
      resumable: { ok: false, reason: 'Not signed in' },
      agentStatus: 'not_signed_in',
      agentHint: 'Sign in with the CLI',
    })
    signedInWith(off)
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: { ...liveView({ models: null, modes: null }), session: off },
    })
    await open('/sessions/S1')
    const resume = () => wrapper.find('[data-test=resume]')
    expect(resume().attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-test=not-resumable]').text()).toBe(
      'Not signed in. Sign in with the CLI',
    )
    reload()

    // The folder is gone: the core's reason.
    const why = "/w doesn't exist or isn't a folder."
    const moved = ended({ resumable: { ok: false, reason: why } })
    signedInWith(moved)
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: { ...liveView({ models: null, modes: null }), session: moved },
    })
    await open('/sessions/S1')
    expect(resume().attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-test=not-resumable]').text()).toBe(why)
    reload()

    // The history cannot be read.
    signedInWith(ended())
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: { ...liveView({ unavailable: true, models: null, modes: null }), session: ended() },
    })
    await open('/sessions/S1')
    expect(wrapper.find('[data-test=items-unavailable]').text()).toBe(
      "This conversation's history is no longer available.",
    )
    expect(resume().attributes('disabled')).toBeDefined()
    await resume().trigger('click')
    await settle()
    expect(calls.some((c) => c.path === '/api/sessions/S1/resume')).toBe(false)
  })

  it('marks stay when the session ends', async () => {
    await openLive(
      liveView({
        turnRunning: true,
        items: [{ type: 'user', text: 'first' }],
        queued: [{ queueId: 'p2', text: 'later' }],
        pending: [
          {
            requestId: 'g1-r1',
            kind: 'permission',
            title: 'Edit a.txt',
            body: null,
            options: [{ id: 'ok', label: 'Allow' }],
          },
        ],
      }),
    )
    const reads = calls.filter((c) => c.path === '/api/sessions/S1/items').length
    expect(shown()).toEqual(['user:first', 'queued:later:Queued'])
    await send(
      ev(6, 'prompt_dropped', { queueId: 'p2' }),
      ev(7, 'request_closed', { requestId: 'g1-r1', outcome: 'cancelled', label: null }),
      ev(8, 'turn_ended', { reason: 'interrupted' }),
      ev(9, 'updated', ended({ exitReason: 'exit code 1: boom' })),
    )
    expect(shown()).toEqual([
      'user:first',
      'user:later:Not sent',
      'request:Edit a.txt:Cancelled',
      'notice:Interrupted.',
    ])
    expect(wrapper.find('[data-test=request]').exists()).toBe(false)
    expect(wrapper.find('[data-test=exited]').text()).toBe('work exited: exit code 1: boom')
    expect(calls.filter((c) => c.path === '/api/sessions/S1/items')).toHaveLength(reads)
  })

  // The conversation area has no Remove (PRD-07 decision 14): the sidebar card's × asks.
  it('remove confirmation for live sessions', async () => {
    await openLive()
    const removeS1 = () => wrapper.findAll('[data-test=delete-session]')[1]!
    await removeS1().trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-session-text]').text()).toBe(
      'End and remove "Title S1" from Alweice Hub? The agent will be stopped. The conversation stays in work\'s own history; you can add it back later.',
    )
    await button('Cancel').trigger('click')
    await settle()

    // Once ended, PRD-04's question.
    await send(ev(6, 'updated', ended()))
    await removeS1().trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-session-text]').text()).toBe(
      'Remove "Title S1" from Alweice Hub? The conversation stays in work\'s own history; you can add it back later.',
    )
  })

  it('agent removal counts running sessions', async () => {
    signedInWith(
      sessionOf('S1', { state: 'running' }),
      sessionOf('S2', { state: 'waiting' }),
      sessionOf('S3'),
      sessionOf('S4', { agentId: 'A2', state: 'running' }),
    )
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A1'), agentOf('A2', { name: 'job', dirPath: '/h/.job' })] },
    })
    await open('/agents')
    const removeOf = async (row: number) => {
      await wrapper
        .findAll('[data-test=agent]')
        [row]!.findAll('button')
        .find((b) => b.text() === 'Remove')!
        .trigger('click')
      await settle()
      return wrapper.find('[data-test=remove-text]').text()
    }
    expect(await removeOf(0)).toBe(
      'Remove "work"? Removes only this entry from the Hub; the folder /h/.claude is left alone. Its 3 conversation(s) will also be removed from the list. 2 of them are running and will be ended.',
    )
    await button('Cancel').trigger('click')
    await settle()
    // None running: no such sentence.
    lastSocket().serverOpen()
    await send(ev(1, 'updated', sessionOf('S4', { agentId: 'A2' }), 'S4'))
    expect(await removeOf(1)).toBe(
      'Remove "job"? Removes only this entry from the Hub; the folder /h/.job is left alone. Its 1 conversation(s) will also be removed from the list.',
    )
  })
})
