import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Session } from '../src/api'
import { loadDraft, saveDraft } from '../src/draft'
import { sessionsState } from '../src/sessions'
import { closeDialog } from '../src/ui'
import {
  answer,
  calls,
  COMPACT,
  error,
  lastSocket,
  later,
  open,
  PLUGINS,
  RESUME,
  router,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  unfold,
  useFakeCore,
  wrapper,
  LAUNCH,
} from './harness'
import { listed, machine, plugin, viewOf } from './project-plugins-helpers'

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

const sidebar = () => wrapper.find('aside')

describe('sidebar', () => {
  it('sidebar marks waiting and ended sessions', async () => {
    signedInWith(
      sessionOf('S1', { state: 'running' }),
      sessionOf('S2', { state: 'waiting' }),
      sessionOf('S3', { state: 'ended' }),
    )
    await open('/agents')
    const rows = sidebar().findAll('[data-test=session]')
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
  // The first read is the one this test answers: since PRD-14, coming back to a conversation
  // does not read it again.
  it('live items follow events', async () => {
    const items = later()
    signedInWith(sessionOf('S1', { state: 'running' }), sessionOf('S2'))
    answer('GET /api/sessions/S1/items', items.reply)
    await open('/sessions/S1')
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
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
    // The turn ended in the snapshot: its groups opened to see every item.
    await unfold()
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
    await unfold()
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
    await unfold()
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
    await unfold()
    expect(shown()).toEqual(['user:lost:Not sent', 'user:fine', 'user:later', 'user:more:Not sent'])
  })

  describe('a message the agent refuses after it was sent (PRD-49)', () => {
    const sendError = () => wrapper.find('[data-test=send-error]')
    async function enter(text: string) {
      const input = wrapper.find('[data-test=chat-input]')
      await input.setValue(text)
      await input.trigger('keydown', { key: 'Enter' })
      await settle()
    }

    it('says why under the field: after the answer', async () => {
      answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p3' } })
      await openLive(liveView({ turnRunning: true }))
      await enter('plan B')
      await send(ev(6, 'prompt_queued', { queueId: 'p3', text: 'plan B' }))
      expect(sendError().exists()).toBe(false)
      await send(ev(7, 'prompt_dropped', { queueId: 'p3', reason: 'Too long' }))
      expect(shown()).toEqual(['user:plan B:Not sent'])
      expect(sendError().text()).toBe('Too long')
    })

    it('says why under the field: before the answer', async () => {
      const sent = later()
      answer('POST /api/sessions/S1/prompts', sent.reply)
      await openLive(liveView({ turnRunning: true }))
      await enter('plan B')
      await send(
        ev(6, 'prompt_queued', { queueId: 'p3', text: 'plan B' }),
        ev(7, 'prompt_dropped', { queueId: 'p3', reason: 'Too long' }),
      )
      expect(sendError().exists()).toBe(false)
      sent.give({ status: 202, body: { queueId: 'p3' } })
      await settle()
      expect(shown()).toEqual(['user:plan B:Not sent'])
      expect(sendError().text()).toBe('Too long')
    })

    it("says nothing for another window's, or without a reason", async () => {
      const sent = later()
      answer('POST /api/sessions/S1/prompts', sent.reply)
      await openLive(
        liveView({ turnRunning: true, queued: [{ queueId: 'p2', text: 'theirs' }] }),
      )
      // Theirs is refused while this window sends its own.
      await enter('mine')
      await send(
        ev(6, 'prompt_queued', { queueId: 'p3', text: 'mine' }),
        ev(7, 'prompt_dropped', { queueId: 'p2', reason: 'Too long' }),
      )
      sent.give({ status: 202, body: { queueId: 'p3' } })
      await settle()
      expect(sendError().exists()).toBe(false)
      await send(ev(8, 'prompt_dropped', { queueId: 'p3' }))
      expect(shown()).toEqual(['user:theirs:Not sent', 'user:mine:Not sent'])
      expect(sendError().exists()).toBe(false)
    })

    it('is not shown in another conversation', async () => {
      answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p3' } })
      await openLive(liveView({ turnRunning: true }))
      await enter('plan B')
      answer('GET /api/sessions/S2/items', {
        status: 200,
        body: { ...liveView(), session: sessionOf('S2', { state: 'running' }) },
      })
      await send(ev(6, 'updated', sessionOf('S2', { state: 'running' }), 'S2'))
      await router.push('/sessions/S2')
      await settle()
      expect(wrapper.find('[data-test=chat-input]').exists()).toBe(true)
      await send(ev(7, 'prompt_dropped', { queueId: 'p3', reason: 'Too long' }))
      expect(sendError().exists()).toBe(false)
    })
  })

  describe('with fake timers', () => {
    afterEach(() => {
      vi.useRealTimers()
    })

    it('stop and stopping', async () => {
      // Taken by the agent, yet the turn goes on until it ends.
      const ok = { status: 202, body: {} }
      answer('POST /api/sessions/S1/interrupt', ok, ok, ok, error(424, 'AGENT_ERROR', 'busy'), ok)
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
    const options = cards()[0]!.findAll('[data-test=request-option]')

    // Answered in another window first: the events tell.
    await options[0]!.trigger('click')
    await settle()
    await send(ev(7, 'request_closed', { requestId: 'g1-r1', outcome: 'answered', label: 'Allow' }))
    expect(cards()).toHaveLength(0)
    expect(shown()).toEqual(['request:Run <b>ls</b>:Allow'])

    // A plan, then cancelled.
    await send(
      ev(8, 'request', {
        requestId: 'g1-r2',
        kind: 'plan',
        title: 'Plan',
        body: 'Step <b>one</b>\nStep two',
        options: [{ id: 'go', label: 'Go' }],
      }),
    )
    await cards()[0]!.find('[data-test=request-option]').trigger('click')
    await settle()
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
  })

  it('model and mode menus', async () => {
    const switched = later()
    answer(
      'PUT /api/sessions/S1/model',
      switched.reply,
      error(424, 'AGENT_REJECTED', 'no'),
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

    // Switched in another window.
    await send(ev(6, 'model_changed', { model: 'm1' }))
    expect(wrapper.find('[id$=session-model]').text()).toContain('Small')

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
    expect(wrapper.find('[id$=session-mode-label]').text()).toBe('Permission mode')
    expect(wrapper.find('[id$=session-mode]').text()).toContain('Ask')
    await send(ev(8, 'mode_changed', { mode: 'plan' }))
    expect(wrapper.find('[id$=session-mode]').text()).toContain('Plan')
  })
})

describe('ending and resuming', () => {
  const ended = (over: Partial<Session> = {}) => sessionOf('S1', { state: 'ended', ...over })

  it('the compact button only shows while the conversation runs', async () => {
    await openLive()
    const compact = () => wrapper.findAll('[data-test=compact]')
    expect(compact()).toHaveLength(1)
    await send(ev(6, 'updated', ended()))
    expect(wrapper.find('[data-test=resume]').exists()).toBe(true)
    expect(compact()).toHaveLength(0)
    // Resumed: running again, the button back.
    await send(ev(7, 'updated', sessionOf('S1', { state: 'running' })))
    expect(wrapper.find('[data-test=chat-input]').exists()).toBe(true)
    expect(compact()).toHaveLength(1)
  })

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

    await send(ev(6, 'updated', ended()))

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
    await resume().trigger('click')
    await settle()
    const posts = () => calls.filter((c) => c.path === '/api/sessions/S1/resume')
    expect(posts()[0]!.method).toBe('POST')
    expect(JSON.parse(posts()[0]!.body!)).toEqual({})
    resumed.give({ status: 200, body: sessionOf('S1', { state: 'running' }) })
    await settle()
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
    await unfold()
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
})

describe('Hub commands', () => {
  const posts = (what: 'prompts' | 'commands') =>
    calls.filter((c) => c.method === 'POST' && c.path === `/api/sessions/S1/${what}`)
  const input = () => wrapper.find('[data-test=chat-input]')
  const typed = () => (input().element as HTMLTextAreaElement).value
  async function enter(text: string) {
    await input().setValue(text)
    await input().trigger('keydown', { key: 'Enter' })
    await settle()
  }

  it('slash commands go to the command route: a message does not wait for the list', async () => {
    answer('GET /api/commands', 'pending')
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p1' } })
    await openLive()
    await enter('hello')
    expect(posts('prompts').map((c) => JSON.parse(c.body!))).toEqual([{ text: 'hello' }])
    expect(posts('commands')).toHaveLength(0)
    expect(typed()).toBe('')
  })

  it('slash commands go to the command route', async () => {
    answer('POST /api/sessions/S1/commands', { status: 202, body: { queueId: 'p3' } })
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p4' } })
    await openLive()

    await enter('/compact keep the API design')
    expect(posts('commands').map((c) => JSON.parse(c.body!))).toEqual([
      { name: 'compact', args: 'keep the API design' },
    ])
    expect(posts('prompts')).toHaveLength(0)
    expect(typed()).toBe('')

    // Not on the list: a message, as typed.
    await enter('/plan go')
    expect(posts('prompts').map((c) => JSON.parse(c.body!))).toEqual([{ text: '/plan go' }])
    expect(posts('commands')).toHaveLength(1)
    expect(typed()).toBe('')

    // Refused: the core's reason, and what was typed stays.
    answer(
      'POST /api/sessions/S1/commands',
      error(409, 'COMMAND_PENDING', 'A compaction is already queued or running'),
    )
    await enter('/compact')
    expect(posts('commands')).toHaveLength(2)
    expect(JSON.parse(posts('commands')[1]!.body!)).toEqual({ name: 'compact' })
    expect(wrapper.find('[data-test=send-error]').text()).toBe(
      'A compaction is already queued or running',
    )
    expect(typed()).toBe('/compact')
  })

  it('slash commands go to the command route: without the list nothing is sent', async () => {
    answer('GET /api/commands', error(400, 'BAD_REQUEST', 'No list'))
    await openLive()
    const reads = () => calls.filter((c) => c.path === '/api/commands')
    expect(reads()).toHaveLength(1)
    await enter('/compact')
    // Read again, failed again: nothing sent, the reason shown, the text kept.
    expect(reads()).toHaveLength(2)
    expect(posts('prompts')).toHaveLength(0)
    expect(posts('commands')).toHaveLength(0)
    expect(wrapper.find('[data-test=send-error]').text()).toBe('No list')
    expect(typed()).toBe('/compact')
  })

  it('slash commands go to the command route: an unreachable list shows Can\'t reach', async () => {
    answer('GET /api/commands', { status: 500 })
    await openLive()
    // The read on signing in is quiet.
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(false)
    await enter('/compact')
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(true)
    expect(calls.filter((c) => c.method === 'POST')).toHaveLength(0)
  })

  const compactButton = () => wrapper.find('[data-test=compact]')

  it('the compact button sends a compaction', async () => {
    const first = later()
    answer(
      'POST /api/sessions/S1/commands',
      first.reply,
      error(409, 'COMMAND_PENDING', 'A compaction is already queued or running'),
    )
    await openLive()
    await input().setValue('a draft')
    await compactButton().trigger('click')
    await settle()
    // On its way: the button cannot be pressed again.
    expect(compactButton().attributes('disabled')).toBeDefined()
    first.give({ status: 202, body: { queueId: 'p3' } })
    await settle()
    expect(posts('commands').map((c) => c.body)).toEqual(['{"name":"compact"}'])
    expect(posts('prompts')).toHaveLength(0)
    // What was typed is left alone; the field to write in has the focus.
    expect(typed()).toBe('a draft')
    expect((document.activeElement as HTMLElement).dataset.test).toBe('chat-input')
    expect(compactButton().attributes('disabled')).toBeUndefined()

    // Refused: the core's reason.
    await input().setValue('')
    await compactButton().trigger('click')
    await settle()
    expect(posts('commands')).toHaveLength(2)
    expect(wrapper.find('[data-test=send-error]').text()).toBe(
      'A compaction is already queued or running',
    )
    expect((document.activeElement as HTMLElement).dataset.test).toBe('chat-input')
  })

  it('the compact button sends a compaction: not while one is queued or running', async () => {
    await openLive(
      liveView({
        turnRunning: true,
        queued: [{ queueId: 'p3', text: '/compact', command: { name: 'compact' } }],
      }),
    )
    expect(compactButton().attributes('disabled')).toBeDefined()
    expect(compactButton().attributes('data-tip')).toBe('A compaction is already queued or running')
    await send(ev(6, 'prompt_dropped', { queueId: 'p3' }))
    expect(compactButton().attributes('disabled')).toBeUndefined()
    expect(compactButton().attributes('data-tip')).toBe('Compact conversation')
  })

  it('the compact button sends a compaction: not while a manual one runs', async () => {
    await openLive(
      liveView({
        turnRunning: true,
        items: [
          { type: 'user', text: '/compact' },
          { type: 'compaction', trigger: 'manual', state: 'pending' },
        ],
      }),
    )
    expect(compactButton().attributes('disabled')).toBeDefined()
    await send(ev(6, 'compact_ended', { ok: true }))
    expect(compactButton().attributes('disabled')).toBeUndefined()
  })

  const compactQueued = (queueId: string, text: string) => ({
    queueId,
    text,
    command: { name: 'compact' },
  })

  it('a queued compaction shows as Compact with a cancel button', async () => {
    await openLive(
      liveView({
        turnRunning: true,
        items: [{ type: 'user', text: 'first' }],
        queued: [
          compactQueued('p3', '/compact keep x'),
          { queueId: 'p4', text: '/compact as text' },
          { queueId: 'p5', text: '/review', command: { name: 'review' } },
        ],
      }),
    )
    await send(ev(6, 'prompt_queued', compactQueued('p6', '/compact')))
    expect(shown()).toEqual([
      'user:first',
      'queued:Compact: keep x:Queued',
      'queued:/compact as text:Queued',
      // A command the list does not have shows as typed.
      'queued:/review:Queued',
      'queued:Compact:Queued',
    ])
    const cancels = wrapper.findAll('[data-test=cancel-queued]')
    expect(cancels).toHaveLength(2)
    for (const c of cancels) {
      expect(c.attributes('aria-label')).toBe('Cancel compaction')
      expect(c.attributes('data-tip')).toBe('Cancel compaction')
    }
    const rows = wrapper.findAll('[data-item=queued]')
    expect(rows[1]!.find('[data-test=cancel-queued]').exists()).toBe(false)
    expect(rows[2]!.find('[data-test=cancel-queued]').exists()).toBe(false)

    // Cancelled: the row goes once the core says it was dropped.
    answer('DELETE /api/sessions/S1/queue/p3', { status: 204 })
    await cancels[0]!.trigger('click')
    await settle()
    expect(calls.filter((c) => c.method === 'DELETE').map((c) => c.path)).toEqual([
      '/api/sessions/S1/queue/p3',
    ])
    expect((document.activeElement as HTMLElement).dataset.test).toBe('chat-input')
    expect(shown()).toHaveLength(5)
    await send(ev(7, 'prompt_dropped', { queueId: 'p3' }))
    expect(shown()).toEqual([
      'user:first',
      'queued:/compact as text:Queued',
      'queued:/review:Queued',
      'queued:Compact:Queued',
    ])

    // Started already: no error shown, the events tell.
    answer('DELETE /api/sessions/S1/queue/p6', error(404, 'NOT_QUEUED', 'Not queued'))
    await wrapper.find('[data-test=cancel-queued]').trigger('click')
    await settle()
    expect(calls.filter((c) => c.method === 'DELETE').at(-1)!.path).toBe(
      '/api/sessions/S1/queue/p6',
    )
    expect(wrapper.find('[role=alert]').exists()).toBe(false)
    expect((document.activeElement as HTMLElement).dataset.test).toBe('chat-input')
  })

  it('a queued compaction shows as Compact with a cancel button: as typed without the list', async () => {
    answer('GET /api/commands', 'pending')
    await openLive(
      liveView({ turnRunning: true, queued: [compactQueued('p3', '/compact keep x')] }),
    )
    expect(shown()).toEqual(['queued:/compact keep x:Queued'])
    expect(wrapper.find('[data-test=cancel-queued]').exists()).toBe(false)
  })
})

describe('/plugins', () => {
  const OF_S1 = 'GET /api/plugins/sessions/S1'
  const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
  const input = () => byTest('chat-input')
  const typed = () => (input().element as HTMLTextAreaElement).value
  const isOpen = () => wrapper.find('dialog').exists()
  const search = () => (byTest('plugin-search').element as HTMLInputElement).value
  const posts = () => calls.filter((c) => c.method === 'POST').map((c) => c.path)

  beforeEach(() => {
    answer('GET /api/commands', { status: 200, body: { commands: [COMPACT, RESUME, PLUGINS] } })
    answer(OF_S1, listed({ plugins: [plugin('jira'), plugin('docs')] }))
  })
  afterEach(closeDialog)

  async function type(text: string) {
    await input().setValue(text)
    await settle()
  }
  async function enter() {
    await input().trigger('keydown', { key: 'Enter' })
    await settle()
  }

  it.each([
    ['/plugins', ''],
    ['/plugins jira', 'jira'],
  ])('%s: opens the dialog once sent, and is not sent', async (text, query) => {
    await openLive()
    await type(text)
    expect(isOpen()).toBe(false)
    // Nor the list of earlier conversations.
    expect(byTest('earlier-menu').exists()).toBe(false)
    expect(calls.some((c) => c.path.includes('/existing-sessions'))).toBe(false)
    saveDraft('local/S1', text)
    await enter()
    expect(wrapper.get('dialog h2').text()).toBe('Project plugins')
    expect(search()).toBe(query)
    expect(typed()).toBe('')
    expect(loadDraft('local/S1')).toBeNull()
    expect(posts()).toEqual([])
  })

  it('with the Send button, while the agent works', async () => {
    setTouchPrimary(true)
    await openLive(liveView({ turnRunning: true }), { turnRunning: true })
    await type('/plugins')
    await byTest('send').trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    expect(posts()).toEqual([])
  })

  it('picked from the command list, it waits to be sent', async () => {
    await openLive()
    ;(input().element as HTMLElement).focus()
    await type('/p')
    await input().trigger('keydown', { key: 'ArrowDown' })
    await enter()
    expect(typed()).toBe('/plugins ')
    expect(byTest('slash-menu').exists()).toBe(false)
    expect(isOpen()).toBe(false)
    await enter()
    expect(isOpen()).toBe(true)
  })

  it('sent before the command list was read', async () => {
    const list = later()
    answer('GET /api/commands', list.reply)
    await openLive()
    await type('/plugins docs')
    await enter()
    expect(isOpen()).toBe(false)
    list.give({ status: 200, body: { commands: [COMPACT, RESUME, PLUGINS] } })
    await settle()
    expect(search()).toBe('docs')
    expect(typed()).toBe('')
    expect(posts()).toEqual([])
  })

  it('without the command list nothing is sent, and it says why', async () => {
    answer('GET /api/commands', error(503, 'BUSY', 'not now'))
    await openLive()
    await type('/plugins')
    await enter()
    expect(isOpen()).toBe(false)
    expect(byTest('send-error').text()).toBe('not now')
    expect(typed()).toBe('/plugins')
    expect(posts()).toEqual([])
  })

  it('another name is a message', async () => {
    await openLive()
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p1' } })
    await type('/pluginsx')
    await enter()
    expect(isOpen()).toBe(false)
    expect(posts()).toEqual(['/api/sessions/S1/prompts'])
  })

  it('on another machine too old to know it: says so, and is not sent', async () => {
    const S1 = sessionOf('S1', { state: 'running', owner: LAUNCH })
    const api = '/api/machines/a/api'
    const old = machine('a', { features: ['files', 'plugins'], remoteVersion: '0.14.0' })
    signedInWith()
    answer('GET /api/launches', { status: 200, body: { owners: [LAUNCH] } })
    answer('GET /api/machines', { status: 200, body: { machines: [old], configHosts: [] } })
    answer(`GET ${api}/sessions`, { status: 200, body: { sessions: [S1], seq: 0, run: 'Ra' } })
    answer(`GET ${api}/agents`, { status: 200, body: { agents: [agentOf()] } })
    answer(`GET ${api}/quotas`, { status: 200, body: { seq: 0, quotas: [] } })
    answer(`GET ${api}/sessions/S1/items`, viewOf(S1))
    answer(`GET ${api}/commands`, { status: 200, body: { commands: [COMPACT, RESUME] } })
    await open('/m/a/sessions/S1')
    await type('/plugins')
    expect(byTest('earlier-menu').exists()).toBe(false)
    await enter()
    expect(byTest('plugins-notice').text()).toBe(
      'box-a runs Hub 0.14.0. Update it in Machines to manage its plugins.',
    )
    expect(typed()).toBe('')
    expect(posts()).toEqual([])
    expect(calls.some((c) => c.path.includes('/plugins'))).toBe(false)
  })
})

describe('/resume', () => {
  const LIST = 'GET /api/agents/A1/existing-sessions?cwd=%2Fw&session=S1'
  const LIST_S2 = 'GET /api/agents/A1/existing-sessions?cwd=%2Fw&session=S2'
  const IMPORT = 'POST /api/sessions/import'
  const row = (agentSessionId: string, title: string, updatedAt: number | null = 1765000000) => ({
    agentSessionId,
    title,
    updatedAt,
    added: false,
  })
  const found = (...sessions: unknown[]) => ({ status: 200, body: { sessions } })
  // As the core gives them: S1 is the one shown, S2 on the list under another name.
  const FOUND = found(
    row('x1', 'Login page'),
    row('agent-S1', 'This one'),
    row('agent-S2', 'Title S2 before'),
    row('x2', '', null),
    row('x3', 'Fix <b>login</b>'),
  )
  const talked = { items: [{ type: 'user', text: 'hi' }] }

  const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
  const menu = () => byTest('earlier-menu')
  const options = () => wrapper.findAll('[data-test=earlier-option]')
  const ids = () => options().map((o) => o.attributes('data-id'))
  const selected = () =>
    options()
      .filter((o) => o.attributes('aria-selected') === 'true')
      .map((o) => o.attributes('data-id'))
  const input = () => byTest('chat-input')
  const typed = () => (input().element as HTMLTextAreaElement).value
  const reads = () => calls.filter((c) => c.path.includes('/existing-sessions'))
  const posts = () =>
    calls
      .filter((c) => c.method === 'POST' && /\/(prompts|commands|interrupt|import|resume)$/.test(c.path))
      .map((c) => c.path.slice('/api/sessions/'.length))

  beforeEach(() => {
    answer('GET /api/commands', { status: 200, body: { commands: [COMPACT, RESUME] } })
    answer(LIST, FOUND)
  })

  async function type(text: string) {
    await input().setValue(text)
    await settle()
  }
  async function press(key: string) {
    await input().trigger('keydown', { key })
    await settle()
  }
  /** What picking a conversation not on the list yet asks for; it goes on being resumed. */
  function added(id = 'S9', agentSessionId = 'x1') {
    answer(IMPORT, { status: 201, body: sessionOf(id, { agentSessionId }) })
    answer(`POST /api/sessions/${id}/resume`, 'pending')
  }

  it('typed, or picked from the command list: opens and reads once', async () => {
    await openLive()
    ;(input().element as HTMLElement).focus()
    await type('/')
    expect(byTest('slash-menu').exists()).toBe(true)
    await press('ArrowUp')
    await press('Enter')
    expect(typed()).toBe('/resume ')
    expect(menu().exists()).toBe(true)
    expect(byTest('slash-menu').exists()).toBe(false)
    expect(document.activeElement).toBe(input().element)
    await type('/resume')
    expect(menu().exists()).toBe(true)
    expect(byTest('slash-menu').exists()).toBe(false)
    expect(reads()).toHaveLength(1)

    // Closed and opened again: read again.
    await type('')
    expect(menu().exists()).toBe(false)
    await type('/resume')
    expect(reads()).toHaveLength(2)
  })

  it('lists them as the core does, without the one shown', async () => {
    await openLive()
    await type('/resume')
    const shows = options().map((o) => [
      o.find('[data-test=earlier-title]').text(),
      o.find('[data-test=earlier-time]').text(),
      o.find('[data-test=earlier-in-sidebar]').exists(),
    ])
    const time = new Date(1765000000 * 1000).toLocaleString()
    expect(shows).toEqual([
      ['Login page', time, false],
      ['Title S2', time, true],
      ['New conversation', '', false],
      ['Fix <b>login</b>', time, false],
    ])
    expect(byTest('earlier-in-sidebar').text()).toBe('In sidebar')
    expect(selected()).toEqual(['x1'])
  })

  it("another agent's conversation with the same id is not this one's", async () => {
    signedInWith(sessionOf('S1', { state: 'running' }), sessionOf('S2', { agentId: 'A2' }))
    answer('GET /api/sessions/S1/items', { status: 200, body: liveView() })
    await open('/sessions/S1')
    await type('/resume before')
    expect(ids()).toEqual(['agent-S2'])
    expect(byTest('earlier-in-sidebar').exists()).toBe(false)
  })

  it('typing on filters what was read, by the names shown', async () => {
    await openLive()
    await type('/resume LOGIN')
    expect(ids()).toEqual(['x1', 'x3'])
    expect(selected()).toEqual(['x1'])
    await press('ArrowDown')
    expect(selected()).toEqual(['x3'])
    await type('/resume title s2')
    expect(ids()).toEqual(['agent-S2'])
    expect(selected()).toEqual(['agent-S2'])
    await type('/resume before')
    expect(ids()).toEqual([])
    await type('/resume new conv')
    expect(ids()).toEqual(['x2'])
    expect(selected()).toEqual(['x2'])
    expect(reads()).toHaveLength(1)
  })

  it.each([
    ['reading', 'pending' as const, '/resume', 'Looking for earlier conversations…', false],
    ['none', found(), '/resume', 'No earlier conversations for work in /w.', false],
    ['only this one', found(row('agent-S1', '')), '/resume', 'No earlier conversations for work in /w.', false],
    ['no match', FOUND, '/resume zzz', 'No matching conversations.', false],
    ['failed', error(424, 'LIST_FAILED', 'boom'), '/resume', "Couldn't list work's conversations: boom", true],
  ])('says so: %s', async (_, reply, text, says, isError) => {
    answer(LIST, reply)
    await openLive()
    await type(text)
    expect(byTest('earlier-status').text()).toBe(says)
    expect(byTest('earlier-status').attributes('role') === 'alert').toBe(isError)
    expect(options()).toHaveLength(0)
    // Nothing to pick: Enter does nothing either.
    await press('Enter')
    expect(posts()).toEqual([])
    expect(typed()).toBe(text)
  })

  it('Escape closes it until the text changes; neither Enter nor Send sends it', async () => {
    await openLive()
    await type('/resume log')
    await byTest('send').trigger('click')
    await settle()
    await press('Escape')
    expect(menu().exists()).toBe(false)
    expect(byTest('slash-menu').exists()).toBe(false)
    await press('Enter')
    await byTest('send').trigger('click')
    await settle()
    expect(menu().exists()).toBe(false)
    expect(typed()).toBe('/resume log')
    expect(posts()).toEqual([])
    await type('/resume lo')
    expect(menu().exists()).toBe(true)
    expect(reads()).toHaveLength(2)
  })

  it('Enter before the command list is read: not sent, and it opens once that is there', async () => {
    const list = later()
    answer('GET /api/commands', list.reply)
    await openLive()
    await type('/resume')
    await press('Enter')
    expect(menu().exists()).toBe(false)
    list.give({ status: 200, body: { commands: [COMPACT, RESUME] } })
    await settle()
    expect(menu().exists()).toBe(true)
    expect(posts()).toEqual([])
    expect(typed()).toBe('/resume')
  })

  it.each(['/resumex', ' /resume', '/Resume'])('%s is a message', async (text) => {
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'p1' } })
    await openLive()
    await type(text)
    expect(menu().exists()).toBe(false)
    await press('Enter')
    expect(posts()).toEqual(['S1/prompts'])
    expect(JSON.parse(calls.at(-1)!.body!)).toEqual({ text })
  })

  it('picked from one with content: opened beside it, whose field is empty on coming back', async () => {
    added()
    await openLive(liveView(talked))
    await type('/resume login')
    await press('Enter')
    expect(posts()).toEqual(['import', 'S9/resume'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
    await router.push('/sessions/S1')
    await settle()
    expect(typed()).toBe('')
    expect(menu().exists()).toBe(false)
    expect(reads()).toHaveLength(1)
  })

  it('while a turn runs: picked all the same, and the turn is left alone', async () => {
    added()
    await openLive(liveView({ ...talked, turnRunning: true }))
    await type('/resume')
    await options()[0]!.trigger('mousedown')
    await settle()
    expect(posts()).toEqual(['import', 'S9/resume'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
  })

  it('could not be added: the reason under the field, gone once another is picked', async () => {
    const again = later()
    answer(IMPORT, error(404, 'SESSION_NOT_IN_FOLDER', 'Not in this folder.'), again.reply)
    await openLive()
    await type('/resume')
    await press('Enter')
    expect(byTest('send-error').text()).toBe('Not in this folder.')
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(typed()).toBe('/resume')
    expect(ids()).toHaveLength(4)
    await press('ArrowDown')
    await press('ArrowDown')
    await press('Enter')
    expect(byTest('send-error').exists()).toBe(false)
    expect(JSON.parse(calls.at(-1)!.body!)).toMatchObject({ agentSessionId: 'x2' })
  })

  it('picked twice: added once', async () => {
    answer(IMPORT, 'pending')
    await openLive()
    await type('/resume')
    const first = options()[0]!
    await Promise.all([first.trigger('mousedown'), first.trigger('mousedown')])
    await settle()
    await options()[1]!.trigger('mousedown')
    await press('Enter')
    expect(posts()).toEqual(['import'])
    expect(menu().attributes('aria-busy')).toBe('true')
    expect(ids()).toHaveLength(4)
  })

  it('another conversation shown while it is read: the answer is not for that one', async () => {
    const slow = later()
    answer(LIST, slow.reply)
    const other = later()
    answer(LIST_S2, other.reply)
    signedInWith(sessionOf('S1', { state: 'running' }), sessionOf('S2', { state: 'running' }))
    answer('GET /api/sessions/S1/items', { status: 200, body: liveView() })
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: { ...liveView(), session: sessionOf('S2', { state: 'running' }) },
    })
    localStorage.setItem('alweice-draft-v2', JSON.stringify({ 'local/S2': '/resume' }))
    await open('/sessions/S1')
    await type('/resume')
    await router.push('/sessions/S2')
    await settle()
    // Its own draft opens its own list.
    expect(reads()).toHaveLength(2)
    slow.give(FOUND)
    await settle()
    expect(options()).toHaveLength(0)
    other.give(found(row('y1', 'Other')))
    await settle()
    expect(ids()).toEqual(['y1'])
  })

  it('the core not reached: read again once it is back', async () => {
    answer(LIST, 'network-error', FOUND)
    await openLive()
    await type('/resume')
    expect(byTest('unreachable').exists()).toBe(true)
    await byTest('unreachable').find('button').trigger('click')
    await settle()
    expect(typed()).toBe('/resume')
    expect(ids()).toHaveLength(4)
  })

  it("on another machine: read through it", async () => {
    const at = '/api/machines/a/api'
    const box = { id: 'a', name: 'box', state: 'connected', compatible: true, actions: [], warnings: [] }
    const S1 = sessionOf('S1', { state: 'running', owner: LAUNCH })
    signedInWith()
    answer('GET /api/launches', { status: 200, body: { owners: [LAUNCH] } })
    answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
    answer(`GET ${at}/sessions`, {
      status: 200,
      body: { sessions: [S1], seq: 0, run: 'A' },
    })
    answer(`GET ${at}/agents`, { status: 200, body: { agents: [] } })
    answer(`GET ${at}/quotas`, { status: 200, body: { seq: 0, quotas: [] } })
    answer(`GET ${at}/commands`, { status: 200, body: { commands: [COMPACT, RESUME] } })
    answer(`GET ${at}/sessions/S1/items`, { status: 200, body: { ...liveView(), session: S1 } })
    answer(`GET ${at}/agents/A1/existing-sessions?cwd=%2Fw&session=S1`, FOUND)
    await open('/m/a/sessions/S1')
    await type('/')
    await type('/resume')
    expect(ids()).toHaveLength(4)
  })
})
