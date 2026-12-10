import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { effectScope, nextTick, type EffectScope } from 'vue'
import { resetSession, session } from '../src/session'
import {
  addSession,
  kindOf,
  openId,
  reloadSessions,
  removeSessions,
  replaceSession,
  replaceSessionFrom,
  resetSessions,
  sessionsState,
  startSeenReporter,
  STATUS_ORDER,
  statusOf,
  titleOf,
  watchSignIn,
} from '../src/sessions'
import type { Session } from '../src/api'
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
  unfold,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const ids = () => sessionsState.sessions?.map((s) => s.id)

describe('sessions.ts', () => {
  it('sessions load after signing in and clear after signing out', async () => {
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' },
    })
    const scope = effectScope()
    scope.run(() => watchSignIn())
    try {
      await flushPromises()
      expect(calls.filter((c) => c.path === '/api/sessions')).toHaveLength(0)

      session.phase = 'ready'
      session.signedIn = true
      await nextTick()
      await flushPromises()
      expect(calls.filter((c) => c.path === '/api/sessions')).toHaveLength(1)
      expect(calls.filter((c) => c.path === '/api/agents').length).toBeGreaterThanOrEqual(1)
      expect(ids()).toEqual(['S1'])
      expect(sessionsState.hasAgents).toBe(false)
      expect(sessionsState.agents).toEqual([])

      session.signedIn = false
      await nextTick()
      await flushPromises()
      expect(sessionsState.sessions).toBeNull()
      expect(sessionsState.hasAgents).toBeNull()
      expect(sessionsState.agents).toBeNull()
    } finally {
      scope.stop()
    }
  })

  it('removing sessions takes them off the list', () => {
    sessionsState.sessions = [sessionOf('S2'), sessionOf('S1')]
    removeSessions(['S1', 'S9'])
    expect(ids()).toEqual(['S2'])
  })

  it('a newer copy of a session replaces it in place', () => {
    sessionsState.sessions = [
      sessionOf('S3', { updatedAt: 100 }),
      sessionOf('S2', { updatedAt: 200 }),
      sessionOf('S1', { updatedAt: 300 }),
    ]
    replaceSession(sessionOf('S1', { title: 'Newer', updatedAt: 400 }))
    expect(ids()).toEqual(['S3', 'S2', 'S1'])
    expect(sessionsState.sessions![2]!.title).toBe('Newer')
  })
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
  sessionsState.sessions = null
  sessionsState.hasAgents = null
}

const sidebar = () => wrapper.find('aside')
/** The title of the conversation the content area shows, if any. */
const shownTitle = () => {
  const h = wrapper.find('[data-test=narrow-title]')
  return h.exists() ? h.text() : null
}
const empty = () => wrapper.find('[data-test=empty]').exists()

describe('layout', () => {
  it('layout: sidebar and content', async () => {
    signedInWith()
    await open('/')
    expect(sidebar().attributes('aria-label')).toBe('Conversations')
    expect(wrapper.find('[data-test=tabs]').exists()).toBe(false)
    expect(wrapper.find('[data-test=content] h1').text()).toBe('No conversations yet')
    reload()

    answer('GET /api/auth/state', state(true, false))
    await open('/login')
    expect(wrapper.find('aside').exists()).toBe(false)
    expect(wrapper.find('input[type=password]').exists()).toBe(true)
  })

  it('sidebar states', async () => {
    // Still loading.
    signedInWith()
    answer('GET /api/sessions', 'pending')
    await open('/')
    expect(sidebar().text()).toContain('Loading…')
    reload()

    // No agent, even while the list is on its way.
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    await open('/')
    expect(sidebar().find('[data-test=sidebar-no-agents]').text()).toBe('No agents registered yet.')
    expect(sidebar().text()).not.toContain('Loading…')
    reload()

    // An agent and no sessions.
    signedInWith()
    await open('/')
    expect(sidebar().find('[data-test=sidebar-no-sessions]').text()).toBe(
      'No conversations on this machine yet',
    )
    reload()

    // Sessions.
    signedInWith(sessionOf('S2', { title: '' }), sessionOf('S1', { agentName: 'job', cwd: '/x' }))
    await open('/')
    const rows = sidebar().findAll('[data-test=session]')
    expect(rows.map((r) => r.find('[data-test=session-title]').text())).toEqual([
      'New conversation',
      'Title S1',
    ])
    expect(rows[1]!.find('[data-test=session-agent]').text()).toBe('job')
    expect(sidebar().find('[data-test=add-existing]').exists()).toBe(false)
  })
})

describe('a session', () => {
  const items = (over: Partial<Session> = {}, list: unknown[] = []) => ({
    status: 200,
    body: { items: list, unavailable: false, session: sessionOf('S1', over), pending: [], queued: [] },
  })

  it('session header', async () => {
    signedInWith(sessionOf('S1', { title: '', agentSessionId: 'abc-123', cwd: 'D:\\w' }))
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A1', { dirPath: '/h/.claude-secret' })] },
    })
    answer(
      'GET /api/sessions/S1/items',
      items({ title: '', agentSessionId: 'abc-123', cwd: 'D:\\w' }),
    )
    await open('/sessions/S1')
    // No header (PRD-07 decision 10); the narrow-screen bar has the title.
    expect(wrapper.find('[data-test=session-header]').exists()).toBe(false)
    expect(wrapper.find('[data-test=narrow-title]').text()).toBe('New conversation')
    const header = wrapper.find('[data-test=conversation]')
    expect(header.find('[data-test=session-agent]').text()).toBe('work')
    expect(header.find('[data-test=session-cwd]').text()).toBe('D:\\w')
    expect(header.text()).toContain('Session ID')
    expect(header.find('[data-test=session-id]').text()).toBe('abc-123')
    expect(header.find('[data-test=copy-id]').text()).toBe('Copy')
    // Removing is on the sidebar's card, not here (PRD-07 decision 14).
    expect(wrapper.find('[data-test=remove-session]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('.claude-secret')
  })

  it('items: text and tool cards', async () => {
    signedInWith(sessionOf('S1'))
    answer(
      'GET /api/sessions/S1/items',
      items({}, [
        { type: 'user', text: 'hi there' },
        { type: 'assistant', text: 'look: <b>x</b>', messageId: 'm1' },
        { type: 'tool', title: 'Read a.txt', ok: true, toolCallId: 't1' },
        { type: 'tool', title: 'Run <i>it</i>', ok: false },
        { type: 'tool', title: 'Search', ok: null },
      ]),
    )
    await open('/sessions/S1')
    await unfold()
    const list = wrapper.findAll('[data-test=item]')
    expect(list.map((i) => i.attributes('data-item'))).toEqual([
      'user',
      'assistant',
      'tool',
      'tool',
      'tool',
    ])
    expect(list[0]!.text()).toBe('hi there')
    expect(list[1]!.text()).toBe('look: <b>x</b>')
    expect(wrapper.find('[data-test=items] b').exists()).toBe(false)
    expect(wrapper.find('[data-test=items] i').exists()).toBe(false)
    const tools = list.slice(2)
    expect(tools.map((t) => t.find('[data-test=tool-title]').text())).toEqual([
      'Read a.txt',
      'Run <i>it</i>',
      'Search',
    ])
    // Done shows no word; a call without a result in an ended session is not running.
    const states = tools.map((t) => t.find('[data-test=tool]').attributes('data-state'))
    expect(states).toEqual(['done', 'failed', 'done'])
    expect(tools[0]!.find('[data-test=tool-status]').exists()).toBe(false)
    expect(tools[1]!.find('[data-test=tool-status]').text()).toBe('Failed')
    expect(tools[2]!.find('[data-test=tool-status]').exists()).toBe(false)
  })

  it('items: loading and unavailable', async () => {
    signedInWith(sessionOf('S1'))
    await open('/sessions/S1')
    const content = wrapper.find('[data-test=content]')
    expect(content.find('[data-test=items-loading]').text()).toBe(
      'Reading the conversation from work…',
    )
    reload()

    signedInWith(sessionOf('S1'))
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: { items: [], unavailable: true, session: sessionOf('S1'), pending: [], queued: [] },
    })
    await open('/sessions/S1')
    const shown = wrapper.find('[data-test=content]')
    expect(shown.find('[data-test=items-unavailable]').text()).toBe(
      "This conversation's history is no longer available.",
    )
    // Not running: no field; below the conversation the ended bar, whose Resume cannot be
    // pressed.
    expect(shown.find('input').exists()).toBe(false)
    expect(shown.find('textarea').exists()).toBe(false)
    const below = shown.findAll('[data-test=ended] button')
    expect(below.map((b) => b.attributes('data-test'))).toEqual(['more', 'copy-id', 'resume'])
    expect(shown.find('[data-test=resume]').attributes('disabled')).toBeDefined()
  })

  it('opening a session refreshes its title in place', async () => {
    signedInWith(
      sessionOf('S1', { updatedAt: 300 }),
      sessionOf('S2', { updatedAt: 200 }),
      sessionOf('S3', { updatedAt: 100 }),
    )
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: {
        items: [],
        unavailable: false,
        pending: [],
        queued: [],
        session: sessionOf('S2', { title: 'Renamed', updatedAt: 400 }),
      },
    })
    await open('/sessions/S2')
    const titles = sidebar()
      .findAll('[data-test=session-title]')
      .map((t) => t.text())
    expect(titles).toEqual(['Title S3', 'Renamed', 'Title S1'])
    expect(shownTitle()).toBe('Renamed')
  })

  it('a session removed elsewhere disappears when opened', async () => {
    signedInWith(sessionOf('S2'), sessionOf('S1'))
    answer('GET /api/sessions/S1/items', error(404, 'SESSION_NOT_FOUND', 'Session not found.'))
    await open('/sessions/S2')
    await sidebar().findAll('[data-test=session]')[1]!.trigger('click')
    await settle()
    expect(sidebar().findAll('[data-test=session]')).toHaveLength(1)
    expect(sidebar().text()).not.toContain('Title S1')
    // The address stays; the conversation area says it is not there.
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(empty()).toBe(true)
  })

  describe('copying', () => {
    let writeText: ReturnType<typeof vi.fn>

    beforeEach(() => {
      writeText = vi.fn()
      Object.defineProperty(navigator, 'clipboard', {
        value: { writeText },
        configurable: true,
      })
    })

    afterEach(() => {
      vi.useRealTimers()
      Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    })

    it('copy session id', async () => {
      signedInWith(sessionOf('S1', { agentSessionId: 'abc-123' }))
      // The details are under the conversation, once it is read.
      answer('GET /api/sessions/S1/items', items({ agentSessionId: 'abc-123' }))
      await open('/sessions/S1')
      vi.useFakeTimers()
      const copy = () => wrapper.find('[data-test=copy-id]')

      writeText.mockResolvedValue(undefined)
      await copy().trigger('click')
      await vi.advanceTimersByTimeAsync(0)
      expect(writeText).toHaveBeenCalledWith('abc-123')
      expect(copy().text()).toBe('Copied')
      await vi.advanceTimersByTimeAsync(1999)
      expect(copy().text()).toBe('Copied')
      await vi.advanceTimersByTimeAsync(1)
      expect(copy().text()).toBe('Copy')

      writeText.mockRejectedValue(new Error('denied'))
      await copy().trigger('click')
      await vi.advanceTimersByTimeAsync(0)
      expect(copy().text()).toBe("Couldn't copy")
      await vi.advanceTimersByTimeAsync(2000)
      expect(copy().text()).toBe('Copy')
    })
  })

  it('remove a session after confirming', async () => {
    signedInWith(sessionOf('S1', { title: '' }), sessionOf('S2'))
    answer('DELETE /api/sessions/S1', { status: 204 })
    answer('DELETE /api/sessions/S2', error(404, 'SESSION_NOT_FOUND', 'Session not found.'))
    await open('/sessions/S1')
    const deletes = () => calls.filter((c) => c.method === 'DELETE')
    // The sidebar card's × (the conversation area has none, PRD-07 decision 14).
    const removeOf = (id: string) =>
      sidebar()
        .findAll('li')
        .find((li) => li.find(`[href="/sessions/${id}"]`).exists())!
        .get('[data-test=delete-session]')

    // Cancel, then Escape: nothing is removed.
    await removeOf('S1').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-session-text]').text()).toBe(
      'Remove "New conversation" from Alweice Hub? The conversation stays in work\'s own history; you can add it back later.',
    )
    await button('Cancel').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    await removeOf('S1').trigger('click')
    await settle()
    // Escape: the browser fires cancel on the dialog.
    document.querySelector('dialog')!.dispatchEvent(new Event('cancel', { cancelable: true }))
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(deletes()).toHaveLength(0)

    // Remove.
    await removeOf('S1').trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove-session]').trigger('click')
    await settle()
    expect(deletes().map((c) => c.path)).toEqual(['/api/sessions/S1'])
    expect(deletes()[0]!.headers['Content-Type']).toBe('application/json')
    expect(sidebar().text()).not.toContain('New conversation')
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(empty()).toBe(true)

    // Already gone elsewhere (404): taken off all the same.
    await sidebar().find('[data-test=session]').trigger('click')
    await settle()
    await removeOf('S2').trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove-session]').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(sidebar().findAll('[data-test=session]')).toHaveLength(0)
    expect(empty()).toBe(true)
  })
})

describe('agent settings', () => {
  it('agent settings: removing an agent says how many sessions go', async () => {
    const two = [
      sessionOf('S1', { agentId: 'A1' }),
      sessionOf('S2', { agentId: 'A1' }),
      sessionOf('S3', { agentId: 'A2', agentName: 'job' }),
    ]
    signedInWith(...two)
    const both = {
      status: 200,
      body: { agents: [agentOf('A1'), agentOf('A2', { name: 'job', dirPath: '/h/.job' })] },
    }
    answer('GET /api/agents', both)
    answer('DELETE /api/agents/A1', { status: 204 })
    await open('/sessions/S3')
    await router.push('/agents')
    await settle()

    const rows = () => wrapper.findAll('[data-test=agent]')
    // Each agent counts only its own sessions.
    await rows()[1]!
      .findAll('button')
      .find((b) => b.text() === 'Remove')!
      .trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "job"? Removes only this entry from the Hub; the folder /h/.job is left alone. Its 1 conversation(s) will also be removed from the list.',
    )
    await button('Cancel').trigger('click')
    await settle()

    await rows()[0]!
      .findAll('button')
      .find((b) => b.text() === 'Remove')!
      .trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? Removes only this entry from the Hub; the folder /h/.claude is left alone. Its 2 conversation(s) will also be removed from the list.',
    )
    // After the core removed it, the lists say so too.
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A2', { name: 'job', dirPath: '/h/.job' })] },
    })
    answer('GET /api/sessions', { status: 200, body: { sessions: [two[2]], seq: 0, run: 'R' } })
    await wrapper.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    expect(calls.some((c) => c.method === 'DELETE' && c.path === '/api/agents/A1')).toBe(true)
    expect(
      sidebar()
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['Title S3'])
  })

  it('agent settings: no sessions, no extra sentence', async () => {
    signedInWith()
    await open('/agents')
    await button('Remove').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? Removes only this entry from the Hub; the folder /h/.claude is left alone.',
    )
  })

  it('agent settings: removing an agent that is already gone takes its sessions off', async () => {
    signedInWith(sessionOf('S1'))
    answer('DELETE /api/agents/A1', error(404, 'NOT_FOUND', 'Agent not found.'))
    await open('/sessions/S1')
    await router.push('/agents')
    await settle()
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
    await button('Remove').trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    expect(sidebar().find('[data-test=session]').exists()).toBe(false)
    expect(sidebar().text()).toContain('No agents registered yet.')
  })

  it('agent settings: adding an agent refreshes the sidebar', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
    expect(sidebar().text()).toContain('No agents registered yet.')
    answer('POST /api/agents', { status: 201, body: agentOf() })
    answer('GET /api/agents', { status: 200, body: { agents: [agentOf()] } })
    await wrapper.find('#add-name').setValue('work')
    await wrapper.find('[data-test=add-form]').trigger('submit')
    await settle()
    expect(sidebar().text()).not.toContain('No agents registered yet.')
    expect(sidebar().find('[data-test=sidebar-no-sessions]').text()).toBe(
      'No conversations on this machine yet',
    )
  })
})

describe('live list', () => {
  const ev = (seq: number, type: string, session: string, data: unknown = {}) => ({
    machine: 'local',
    seq,
    type,
    session,
    data,
  })

  async function connected(...sessions: Session[]) {
    signedInWith(...sessions)
    answer('GET /api/sessions', { status: 200, body: { sessions, seq: 10, run: 'R' } })
    await open('/agents')
    lastSocket().serverOpen()
    lastSocket().serverSend({
      machine: 'local',
      seq: 0,
      type: 'hello',
      session: null,
      data: { run: 'R' },
    })
    await settle()
  }

  it('list follows session events', async () => {
    await connected(
      sessionOf('S1', { updatedAt: 300 }),
      sessionOf('S2', { updatedAt: 200 }),
      sessionOf('S3', { updatedAt: 100 }),
    )
    await sidebar().findAll('[data-test=session]')[0]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S3')
    const send = async (m: unknown) => {
      lastSocket().serverSend(m)
      await settle()
    }

    // Already in the list's snapshot: dropped.
    await send(ev(10, 'session.added', 'S9', sessionOf('S9', { updatedAt: 900 })))
    expect(ids()).toEqual(['S3', 'S2', 'S1'])

    await send(ev(11, 'session.added', 'S4', sessionOf('S4', { state: 'running', updatedAt: 50 })))
    expect(ids()).toEqual(['S4', 'S3', 'S2', 'S1'])

    await send(ev(12, 'session.updated', 'S2', sessionOf('S2', { title: 'Better', updatedAt: 400 })))
    expect(ids()).toEqual(['S4', 'S3', 'S2', 'S1'])
    expect(sidebar().findAll('[data-test=session-title]')[2]!.text()).toBe('Better')

    await send(ev(13, 'session.state', 'S4', { state: 'waiting', models: [], modes: [] }))
    expect(sessionsState.sessions!.find((s) => s.id === 'S4')!.state).toBe('waiting')

    // Removed in another window: off the list here too, and the conversation area is empty.
    await send(ev(14, 'session.removed', 'S3'))
    expect(ids()).toEqual(['S4', 'S2', 'S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S3')
    expect(empty()).toBe(true)

    // Events of other kinds leave the list alone.
    await send(ev(15, 'session.text', 'S1', { messageId: 'm', delta: 'x' }))
    expect(ids()).toEqual(['S4', 'S2', 'S1'])

    // Missed too much: the list is read again.
    const lists = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/sessions')
    expect(lists()).toHaveLength(1)
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S7')], seq: 30, run: 'R' },
    })
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(lists()).toHaveLength(2)
    expect(ids()).toEqual(['S7'])
    // The new snapshot counts from now on.
    await send(ev(30, 'session.removed', 'S7'))
    expect(ids()).toEqual(['S7'])
    await send(ev(31, 'session.removed', 'S7'))
    expect(ids()).toEqual([])
  })

  it('events that come while the list is read again are kept', async () => {
    await connected(sessionOf('S1', { state: 'running' }), sessionOf('S2'))
    const reply = later()
    answer('GET /api/sessions', reply.reply)
    const reloading = reloadSessions()
    // Sent by the core after it took the new list, but here before the list.
    lastSocket().serverSend(
      ev(12, 'session.updated', 'S1', sessionOf('S1', { state: 'ended', title: 'Done' })),
    )
    lastSocket().serverSend(ev(11, 'session.added', 'S3', sessionOf('S3')))
    await settle()
    reply.give({
      status: 200,
      body: {
        sessions: [sessionOf('S1', { state: 'running' }), sessionOf('S2'), sessionOf('S3')],
        seq: 11,
        run: 'R',
      },
    })
    await reloading
    await settle()
    const s1 = sessionsState.sessions!.find((s) => s.id === 'S1')!
    expect(s1).toMatchObject({ state: 'ended', title: 'Done' })
    expect(ids()).toHaveLength(3)
  })

  const of = (id: string) => sessionsState.sessions!.find((s) => s.id === id)!
  const send = async (m: unknown) => {
    lastSocket().serverSend(m)
    await settle()
  }
  const folderOf = (cwd: string, over: Partial<Session['folder']> = {}): Session['folder'] => ({
    key: cwd,
    kind: 'unknown',
    repo: null,
    subpath: null,
    branch: null,
    head: null,
    gitError: null,
    missing: false,
    ...over,
  })
  /** A session as an older core sends it: without the marks and the folder. */
  function older(s: Session): Session {
    const { attention: _a, pinnedAt: _p, lastSentAt: _l, folder: _f, ...rest } = s
    return rest as Session
  }

  it('new fields default when the core leaves them out', async () => {
    await connected(older(sessionOf('S1', { cwd: 'D:\\w' })))
    expect(of('S1')).toMatchObject({
      attention: null,
      pinnedAt: null,
      lastSentAt: null,
      folder: folderOf('D:\\w'),
    })

    await send(ev(11, 'session.added', 'S2', older(sessionOf('S2', { cwd: '/x' }))))
    expect(of('S2')).toMatchObject({
      attention: null,
      pinnedAt: null,
      lastSentAt: null,
      folder: folderOf('/x'),
    })

    // An update leaves them as they were: here, the defaults.
    await send(ev(12, 'session.updated', 'S2', older(sessionOf('S2', { title: 'New', cwd: '/x' }))))
    expect(of('S2')).toMatchObject({
      title: 'New',
      attention: null,
      pinnedAt: null,
      lastSentAt: null,
      folder: folderOf('/x'),
    })
  })

  it('session.patch writes the keys it has', async () => {
    await connected(sessionOf('S1', { state: 'running', title: 'One' }), sessionOf('S2'))
    const before = { ...of('S1') }

    await send(ev(11, 'session.patch', 'S1', { attention: 'done' }))
    expect(of('S1')).toEqual({ ...before, attention: 'done' })

    // null is a value: seen.
    await send(ev(12, 'session.patch', 'S1', { attention: null }))
    expect(of('S1')).toEqual(before)

    await send(ev(13, 'session.patch', 'S1', { attention: 'failed' }))
    await send(ev(14, 'session.patch', 'S1', { pinnedAt: 5 }))
    expect(of('S1')).toEqual({ ...before, attention: 'failed', pinnedAt: 5 })

    // The folder is replaced as a whole.
    const folder = folderOf('d:\\w', {
      kind: 'worktree',
      repo: { key: 'd:\\r\\.git', name: 'r', root: 'D:\\r' },
      branch: 'main',
    })
    await send(ev(15, 'session.patch', 'S1', { folder }))
    expect(of('S1').folder).toEqual(folder)

    // Keys that are not a session's fields are ignored.
    const now = { ...of('S1') }
    await send(ev(16, 'session.patch', 'S1', { bogus: 1 }))
    expect(of('S1')).toEqual(now)
    expect('bogus' in of('S1')).toBe(false)

    // A session not on the list: nothing changes.
    const list = JSON.stringify(sessionsState.sessions)
    await send(ev(17, 'session.patch', 'S9', { attention: 'done' }))
    expect(JSON.stringify(sessionsState.sessions)).toBe(list)
    expect(ids()).toEqual(['S2', 'S1'])

    // The other session is left alone throughout.
    expect(of('S2')).toEqual(sessionOf('S2'))
  })

  it('session.patch no newer than the list is dropped', async () => {
    await connected(sessionOf('S1'))
    await send(ev(9, 'session.patch', 'S1', { attention: 'done' }))
    await send(ev(10, 'session.patch', 'S1', { pinnedAt: 3 }))
    expect(of('S1')).toMatchObject({ attention: null, pinnedAt: null })
  })

  it('session.patch that comes while the list is read again is kept', async () => {
    await connected(sessionOf('S1'), sessionOf('S2'))
    const reply = later()
    answer('GET /api/sessions', reply.reply)
    const reloading = reloadSessions()
    lastSocket().serverSend(ev(12, 'session.patch', 'S1', { attention: 'done' }))
    // Already in the new list: not applied again.
    lastSocket().serverSend(ev(11, 'session.patch', 'S2', { pinnedAt: 4 }))
    await settle()
    reply.give({
      status: 200,
      body: { sessions: [sessionOf('S1'), sessionOf('S2', { pinnedAt: 9 })], seq: 11, run: 'R' },
    })
    await reloading
    await settle()
    expect(of('S1').attention).toBe('done')
    expect(of('S2').pinnedAt).toBe(9)
  })

  it('session.updated keeps the marks and the folder', async () => {
    const marked = {
      attention: 'done' as const,
      pinnedAt: 5,
      lastSentAt: 7,
      folder: folderOf('/w', { branch: 'a' }),
    }
    await connected(sessionOf('S1', marked))
    const snapshot = {
      attention: null,
      pinnedAt: null,
      lastSentAt: null,
      folder: folderOf('/w', { branch: 'b' }),
    }

    await send(ev(12, 'session.updated', 'S1', sessionOf('S1', { title: 'New', ...snapshot })))
    expect(of('S1').title).toBe('New')
    expect(of('S1')).toMatchObject(marked)

    // Added again under the same id: taken as sent.
    await send(ev(13, 'session.added', 'S1', sessionOf('S1', { title: 'Again', ...snapshot })))
    expect(of('S1')).toMatchObject({ title: 'Again', ...snapshot })

    // The list read again: taken as read.
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1', marked)], seq: 20, run: 'R' },
    })
    await reloadSessions()
    await settle()
    expect(of('S1')).toMatchObject(marked)
  })

  it('a patch is newer than an older read', async () => {
    await connected(sessionOf('S1'))
    await send(ev(12, 'session.patch', 'S1', { attention: 'done' }))
    replaceSessionFrom(sessionOf('S1', { attention: null }), 11)
    expect(of('S1').attention).toBe('done')
    // A read from after the patch is taken, but its marks never are: they come by patch only.
    replaceSessionFrom(sessionOf('S1', { attention: null, title: 'Read' }), 12)
    expect(of('S1')).toMatchObject({ title: 'Read', attention: 'done' })
  })

  it('a copy put in place keeps the marks and the folder', async () => {
    await connected(
      sessionOf('S1', { state: 'ended', attention: 'done', pinnedAt: 5, lastSentAt: 7 }),
    )
    const stale = sessionOf('S1', {
      state: 'running',
      title: 'Resumed',
      attention: 'done',
      pinnedAt: 5,
      lastSentAt: 7,
      folder: folderOf('/w', { branch: 'old' }),
    })
    const patchedFolder = folderOf('/w', { branch: 'new' })
    await send(ev(11, 'session.patch', 'S1', { attention: null }))
    await send(ev(12, 'session.patch', 'S1', { pinnedAt: null }))
    await send(ev(13, 'session.patch', 'S1', { lastSentAt: 9, folder: patchedFolder }))
    const marks = { attention: null, pinnedAt: null, lastSentAt: 9, folder: patchedFolder }

    // As after resuming: the other fields are taken, the four stay as patched.
    replaceSession(stale)
    expect(of('S1')).toMatchObject({ state: 'running', title: 'Resumed', ...marks })

    // As after starting or adding a conversation whose session.added came first.
    addSession({ ...stale, title: 'Added' })
    expect(of('S1')).toMatchObject({ title: 'Added', ...marks })

    // A read no older than the last change.
    replaceSessionFrom({ ...stale, title: 'Read' }, 13)
    expect(of('S1')).toMatchObject({ title: 'Read', ...marks })

    // Not on the list yet: taken as it is (older core: filled in).
    const { attention: _a, pinnedAt: _p, lastSentAt: _l, folder: _f, ...bare } = sessionOf('S2', {
      cwd: '/x',
    })
    addSession(bare as Session)
    expect(of('S2')).toMatchObject({
      attention: null,
      pinnedAt: null,
      lastSentAt: null,
      folder: folderOf('/x'),
    })
    addSession(sessionOf('S3', { attention: 'failed', pinnedAt: 4 }))
    expect(of('S3')).toMatchObject({ attention: 'failed', pinnedAt: 4 })
  })

  it('list is ordered by when it was added', async () => {
    // Ids are ULIDs: the larger one was added later. Neither state nor updatedAt counts.
    await connected(
      sessionOf('01A', { state: 'running', updatedAt: 900 }),
      sessionOf('01C', { updatedAt: 100 }),
      sessionOf('01B', { state: 'waiting', updatedAt: 500 }),
    )
    expect(ids()).toEqual(['01C', '01B', '01A'])

    // A change keeps its place, also when it ends or starts running.
    lastSocket().serverSend(
      ev(11, 'session.updated', '01A', sessionOf('01A', { state: 'ended', updatedAt: 950 })),
    )
    lastSocket().serverSend(
      ev(12, 'session.updated', '01C', sessionOf('01C', { state: 'running', updatedAt: 960 })),
    )
    await settle()
    expect(ids()).toEqual(['01C', '01B', '01A'])

    // An added one goes where its id puts it.
    lastSocket().serverSend(ev(13, 'session.added', '01BB', sessionOf('01BB', { updatedAt: 1 })))
    await settle()
    expect(ids()).toEqual(['01C', '01BB', '01B', '01A'])
    lastSocket().serverSend(ev(14, 'session.added', '01D', sessionOf('01D', { updatedAt: 1 })))
    await settle()
    expect(ids()).toEqual(['01D', '01C', '01BB', '01B', '01A'])
  })

  it('turn running follows session.state', async () => {
    // From an older core without the field: taken as false.
    const { turnRunning: _, ...old } = sessionOf('S2', { state: 'running' })
    await connected(sessionOf('S1', { state: 'running' }), old as Session)
    const of = (id: string) => sessionsState.sessions!.find((s) => s.id === id)!
    expect(of('S2').turnRunning).toBe(false)

    lastSocket().serverSend(
      ev(11, 'session.state', 'S1', { state: 'running', turnRunning: true, models: [], modes: [] }),
    )
    await settle()
    expect(of('S1')).toMatchObject({ state: 'running', turnRunning: true })
    expect(statusOf(of('S1'))).toBe('working')

    lastSocket().serverSend(
      ev(12, 'session.state', 'S1', { state: 'waiting', turnRunning: true, models: [], modes: [] }),
    )
    await settle()
    expect(statusOf(of('S1'))).toBe('waiting')

    // An event without the field: false.
    lastSocket().serverSend(ev(13, 'session.state', 'S1', { state: 'running', models: [], modes: [] }))
    await settle()
    expect(of('S1').turnRunning).toBe(false)
    expect(statusOf(of('S1'))).toBe('idle')

    // Added or updated by an older core: false as well.
    const { turnRunning: __, ...added } = sessionOf('S3', { state: 'running' })
    lastSocket().serverSend(ev(14, 'session.added', 'S3', added))
    await settle()
    expect(of('S3').turnRunning).toBe(false)
    expect(ids()).toEqual(['S3', 'S2', 'S1'])
  })

  it('statusOf and titleOf', () => {
    expect(statusOf(sessionOf('S1', { state: 'ended' }))).toBe('ended')
    expect(statusOf(sessionOf('S1', { state: 'waiting', turnRunning: true }))).toBe('waiting')
    expect(statusOf(sessionOf('S1', { state: 'waiting', turnRunning: false }))).toBe('waiting')
    expect(statusOf(sessionOf('S1', { state: 'running', turnRunning: true }))).toBe('working')
    expect(statusOf(sessionOf('S1', { state: 'running', turnRunning: false }))).toBe('idle')
    expect(titleOf(sessionOf('S1', { title: '' }))).toBe('New conversation')
    expect(titleOf(sessionOf('S1', { title: 'Fix the build' }))).toBe('Fix the build')
  })

  describe('seen', () => {
    let scope: EffectScope | null = null
    const setVisibility = (v: 'visible' | 'hidden') => {
      Object.defineProperty(document, 'visibilityState', { value: v, configurable: true })
      document.dispatchEvent(new Event('visibilitychange'))
    }
    const startReporter = () => {
      scope = effectScope()
      scope.run(() => startSeenReporter(router))
    }
    const seens = () => calls.filter((c) => c.method === 'POST' && c.path.endsWith('/seen'))

    afterEach(() => {
      scope?.stop()
      scope = null
      setVisibility('visible')
    })

    it('statusOf has six statuses', async () => {
      expect(STATUS_ORDER).toEqual(['waiting', 'failed', 'done', 'working', 'idle', 'ended'])
      const status = (over: Partial<Session>, open: string | null = null) =>
        statusOf(sessionOf('S1', over), open)

      // Waiting comes first, whatever the attention and whichever is open.
      expect(status({ state: 'waiting', attention: 'failed' })).toBe('waiting')
      expect(status({ state: 'waiting', attention: 'done' }, 'S1')).toBe('waiting')
      // A result not seen yet, on a conversation not open.
      expect(status({ state: 'ended', attention: 'failed' })).toBe('failed')
      expect(status({ state: 'running', turnRunning: true, attention: 'done' }, 'S2')).toBe('done')
      expect(status({ state: 'running', attention: 'done' })).toBe('done')
      // Open: seen, so it reads as its state.
      expect(status({ state: 'ended', attention: 'failed' }, 'S1')).toBe('ended')
      expect(status({ state: 'running', turnRunning: true, attention: 'done' }, 'S1')).toBe(
        'working',
      )
      expect(status({ state: 'running', attention: 'done' }, 'S1')).toBe('idle')
      // No attention: the four as before.
      expect(status({ state: 'ended' })).toBe('ended')
      expect(status({ state: 'waiting' })).toBe('waiting')
      expect(status({ state: 'running', turnRunning: true })).toBe('working')
      expect(status({ state: 'running' })).toBe('idle')

      // Left out, `open` is the open conversation now: none until the reporter starts.
      const s1 = sessionOf('S1', { state: 'running', attention: 'done' })
      expect(openId.value).toBe(null)
      expect(statusOf(s1)).toBe('done')
      answer('POST /api/sessions/S1/seen', { status: 204 })
      await connected(s1)
      await router.push('/sessions/S1')
      startReporter()
      expect(openId.value).toBe('S1')
      expect(statusOf(s1)).toBe('idle')
      expect(statusOf(sessionOf('S2', { attention: 'done' }))).toBe('done')
    })

    it('openId follows the route and the tab', async () => {
      await connected(sessionOf('S1'), sessionOf('S2'))
      await router.push('/sessions/S1')
      await settle()
      // Not started: nothing is open.
      expect(openId.value).toBe(null)

      startReporter()
      expect(openId.value).toBe('S1')
      setVisibility('hidden')
      expect(openId.value).toBe(null)
      setVisibility('visible')
      expect(openId.value).toBe('S1')
      await router.push('/')
      expect(openId.value).toBe(null)
      await router.push('/sessions/S2')
      expect(openId.value).toBe('S2')

      // Stopped: back to null, and the tab no longer moves it.
      scope!.stop()
      expect(openId.value).toBe(null)
      setVisibility('hidden')
      setVisibility('visible')
      await router.push('/sessions/S1')
      expect(openId.value).toBe(null)
    })

    it('seen is reported for the open conversation', async () => {
      answer('POST /api/sessions/S1/seen', { status: 204 })
      answer('POST /api/sessions/S2/seen', { status: 204 })
      await connected(sessionOf('S1', { attention: 'done' }), sessionOf('S2'))
      startReporter()
      await settle()
      expect(seens()).toHaveLength(0)

      // Opened with a result not seen yet: told once.
      await router.push('/sessions/S1')
      await settle()
      expect(seens()).toHaveLength(1)
      expect(seens()[0]).toMatchObject({ path: '/api/sessions/S1/seen' })
      expect(JSON.parse(seens()[0]!.body!)).toEqual({})
      // Other changes to the list do not tell it again.
      await send(ev(11, 'session.updated', 'S2', sessionOf('S2', { title: 'x' })))
      expect(seens()).toHaveLength(1)

      // Nothing to see: not told.
      await router.push('/sessions/S2')
      await settle()
      expect(seens()).toHaveLength(1)
      // A result arrives while it is open: told once.
      await send(ev(12, 'session.patch', 'S2', { attention: 'failed' }))
      expect(seens()).toHaveLength(2)
      expect(seens()[1]).toMatchObject({ path: '/api/sessions/S2/seen' })
      await send(ev(13, 'session.patch', 'S2', { attention: null }))
      expect(seens()).toHaveLength(2)

      // In the background: told once the tab is in front again.
      setVisibility('hidden')
      await send(ev(14, 'session.patch', 'S2', { attention: 'done' }))
      expect(seens()).toHaveLength(2)
      setVisibility('visible')
      await settle()
      expect(seens()).toHaveLength(3)
      expect(seens()[2]).toMatchObject({ path: '/api/sessions/S2/seen' })
    })

    it('a seen the core no longer knows is not sent again', async () => {
      answer('POST /api/sessions/S1/seen', error(404, 'SESSION_NOT_FOUND', 'gone'))
      await connected(sessionOf('S1', { attention: 'done' }), sessionOf('S2'))
      await router.push('/sessions/S1')
      startReporter()
      await settle()
      expect(seens()).toHaveLength(1)
      await send(ev(11, 'session.updated', 'S1', sessionOf('S1', { title: 'x' })))
      await settle()
      expect(seens()).toHaveLength(1)
      expect(session.phase).toBe('ready')
    })
  })

  it('kindOf maps agents to kinds', async () => {
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A1'), agentOf('A2', { kind: 'agy', name: 'job' })] },
    })
    await reloadSessions()
    expect(kindOf('A1')).toBe('claude')
    expect(kindOf('A2')).toBe('agy')
    expect(kindOf('A9')).toBe('')

    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A2', { kind: 'other' }), agentOf('A3', { kind: 'claude' })] },
    })
    await reloadSessions()
    expect(kindOf('A1')).toBe('')
    expect(kindOf('A2')).toBe('other')
    expect(kindOf('A3')).toBe('claude')

    resetSessions()
    expect(kindOf('A3')).toBe('')
  })
})
