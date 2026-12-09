import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { effectScope, nextTick } from 'vue'
import { resetSession, session } from '../src/session'
import {
  closeTab,
  openTab,
  removeSessions,
  replaceSession,
  sessionsState,
  watchSignIn,
} from '../src/sessions'
import type { Session } from '../src/api'
import {
  answer,
  button,
  calls,
  error,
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

const ids = () => sessionsState.sessions?.map((s) => s.id)

describe('sessions.ts', () => {
  it('sessions load after signing in and clear after signing out', async () => {
    answer('GET /api/sessions', { status: 200, body: { sessions: [sessionOf('S1')] } })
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
      openTab('S1')

      session.signedIn = false
      await nextTick()
      await flushPromises()
      expect(sessionsState.sessions).toBeNull()
      expect(sessionsState.hasAgents).toBeNull()
      expect(sessionsState.tabs).toEqual([])
    } finally {
      scope.stop()
    }
  })

  it('tabs open once and close without removing the session', () => {
    sessionsState.sessions = [sessionOf('S1'), sessionOf('S2')]
    openTab('S1')
    openTab('S1')
    expect(sessionsState.tabs).toEqual(['S1'])
    openTab('S2')
    expect(sessionsState.tabs).toEqual(['S1', 'S2'])
    closeTab('S1')
    expect(sessionsState.tabs).toEqual(['S2'])
    expect(ids()).toEqual(['S1', 'S2'])
  })

  it('removing sessions closes their tabs', () => {
    sessionsState.sessions = [sessionOf('S1'), sessionOf('S2')]
    openTab('S1')
    openTab('S2')
    removeSessions(['S1'])
    expect(ids()).toEqual(['S2'])
    expect(sessionsState.tabs).toEqual(['S2'])
  })

  it('a newer copy of a session replaces it and resorts', () => {
    sessionsState.sessions = [
      sessionOf('S1', { updatedAt: 300 }),
      sessionOf('S2', { updatedAt: 200 }),
      sessionOf('S3', { updatedAt: 100 }),
    ]
    replaceSession(sessionOf('S3', { title: 'Newer', updatedAt: 400 }))
    expect(ids()).toEqual(['S3', 'S1', 'S2'])
    expect(sessionsState.sessions![0]!.title).toBe('Newer')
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
  answer('GET /api/sessions', { status: 200, body: { sessions } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

/** Like reloading the page: the app forgets everything it held. */
function reload() {
  wrapper.unmount()
  resetSession()
  sessionsState.sessions = null
  sessionsState.hasAgents = null
  sessionsState.tabs = []
}

const sidebar = () => wrapper.find('aside')
const tabTitles = () => wrapper.findAll('[data-test=tab-title]').map((t) => t.text())

describe('layout', () => {
  it('layout: sidebar, tabs and content', async () => {
    signedInWith()
    await open('/agents')
    expect(sidebar().attributes('aria-label')).toBe('Sessions')
    expect(wrapper.find('[data-test=tabs]').exists()).toBe(true)
    expect(wrapper.find('[data-test=content] h1').text()).toBe('Agents')
    reload()

    answer('GET /api/auth/state', state(true, false))
    await open('/login')
    expect(wrapper.find('aside').exists()).toBe(false)
    expect(wrapper.find('[data-test=tabs]').exists()).toBe(false)
    expect(wrapper.find('input[type=password]').exists()).toBe(true)
  })

  it('sidebar states', async () => {
    // Still loading.
    signedInWith()
    answer('GET /api/sessions', 'pending')
    await open('/agents')
    expect(sidebar().text()).toContain('Loading…')
    expect(sidebar().find('button').text()).toBe('Add existing session')
    reload()

    // No agent: register one first, even while the list is on its way.
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    await open('/agents')
    const first = sidebar().find('[data-test=register-first]')
    expect(first.text()).toContain('Register an agent first.')
    expect(first.find('a').attributes('href')).toBe('/agents')
    expect(first.find('a').text()).toBe('Agents')
    expect(sidebar().text()).not.toContain('Loading…')
    reload()

    // An agent and no sessions.
    signedInWith()
    await open('/agents')
    const none = sidebar().find('[data-test=no-sessions]')
    expect(none.text()).toContain('No sessions yet.')
    expect(none.find('button').text()).toBe('Add existing session')
    expect(sidebar().find('button').text()).toBe('Add existing session')
    reload()

    // Sessions.
    signedInWith(sessionOf('S1', { title: '' }), sessionOf('S2', { agentName: 'job', cwd: '/x' }))
    await open('/agents')
    const rows = sidebar().findAll('[data-test=session]')
    expect(rows.map((r) => r.find('[data-test=session-title]').text())).toEqual([
      'Untitled',
      'Title S2',
    ])
    expect(rows[1]!.find('[data-test=session-agent]').text()).toBe('job')
    expect(rows[1]!.find('[data-test=session-cwd]').text()).toBe('/x')
    expect(sidebar().find('button').text()).toBe('Add existing session')
  })

  it('clicking the sidebar opens or switches tabs', async () => {
    signedInWith(sessionOf('S1'), sessionOf('S2'))
    await open('/agents')
    const rows = () => sidebar().findAll('[data-test=session]')
    await rows()[0]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(tabTitles()).toEqual(['Title S1'])
    await rows()[0]!.trigger('click')
    await settle()
    expect(tabTitles()).toEqual(['Title S1'])
    await rows()[1]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
    expect(tabTitles()).toEqual(['Title S1', 'Title S2'])

    // Closing the current tab goes to the last one left; the session stays in the sidebar.
    const closeS2 = wrapper.findAll('[data-test=tab]')[1]!.find('button')
    expect(closeS2.attributes('aria-label')).toBe('Close tab')
    await closeS2.trigger('click')
    await settle()
    expect(tabTitles()).toEqual(['Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(rows()).toHaveLength(2)

    // With no tab left, to the agent page.
    await wrapper.find('[data-test=close-tab]').trigger('click')
    await settle()
    expect(tabTitles()).toEqual([])
    expect(router.currentRoute.value.path).toBe('/agents')
    expect(rows()).toHaveLength(2)
  })

  it('a reload keeps only the tab in the address', async () => {
    signedInWith(sessionOf('S1'), sessionOf('S2'))
    await open('/sessions/S2')
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
    expect(tabTitles()).toEqual(['Title S2'])
    reload()

    await open('/sessions/NOPE')
    expect(tabTitles()).toEqual([])
    expect(router.currentRoute.value.path).toBe('/agents')
  })
})

describe('a session', () => {
  const items = (over: Partial<Session> = {}, list: unknown[] = []) => ({
    status: 200,
    body: { items: list, unavailable: false, session: sessionOf('S1', over) },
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
    const header = wrapper.find('[data-test=session-header]')
    expect(header.find('h1').text()).toBe('Untitled')
    expect(header.find('[data-test=session-agent]').text()).toBe('work')
    expect(header.find('[data-test=session-cwd]').text()).toBe('D:\\w')
    expect(header.text()).toContain('Session ID')
    expect(header.find('[data-test=session-id]').text()).toBe('abc-123')
    expect(header.find('[data-test=copy-id]').text()).toBe('Copy')
    expect(header.find('[data-test=remove-session]').text()).toBe('Remove')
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
    expect(tools[0]!.find('[data-test=tool-status]').text()).toBe('Done')
    expect(tools[1]!.find('[data-test=tool-status]').text()).toBe('Failed')
    expect(tools[2]!.find('[data-test=tool-status]').exists()).toBe(false)
  })

  it('items: loading and unavailable', async () => {
    signedInWith(sessionOf('S1'))
    await open('/sessions/S1')
    const content = wrapper.find('[data-test=content]')
    expect(content.find('[data-test=items-loading]').text()).toBe('Loading…')
    reload()

    signedInWith(sessionOf('S1'))
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: { items: [], unavailable: true, session: sessionOf('S1') },
    })
    await open('/sessions/S1')
    const shown = wrapper.find('[data-test=content]')
    expect(shown.find('[data-test=items-unavailable]').text()).toBe(
      "This session's history is no longer available.",
    )
    // Nothing below the conversation: no field, and the only buttons are Copy and Remove up top.
    expect(shown.find('input').exists()).toBe(false)
    expect(shown.find('textarea').exists()).toBe(false)
    expect(shown.findAll('button').map((b) => b.text())).toEqual(['Remove', 'Copy'])
  })

  it('opening a session refreshes its title and place', async () => {
    signedInWith(
      sessionOf('S1', { updatedAt: 300 }),
      sessionOf('S2', { updatedAt: 200 }),
      sessionOf('S3', { updatedAt: 100 }),
    )
    answer('GET /api/sessions/S3/items', {
      status: 200,
      body: {
        items: [],
        unavailable: false,
        session: sessionOf('S3', { title: 'Renamed', updatedAt: 400 }),
      },
    })
    await open('/sessions/S3')
    const titles = sidebar()
      .findAll('[data-test=session-title]')
      .map((t) => t.text())
    expect(titles).toEqual(['Renamed', 'Title S1', 'Title S2'])
    expect(tabTitles()).toEqual(['Renamed'])
  })

  it('a session removed elsewhere disappears when opened', async () => {
    signedInWith(sessionOf('S1'), sessionOf('S2'))
    answer('GET /api/sessions/S2/items', error(404, 'SESSION_NOT_FOUND', 'Session not found.'))
    await open('/sessions/S1')
    await sidebar().findAll('[data-test=session]')[1]!.trigger('click')
    await settle()
    expect(sidebar().findAll('[data-test=session]')).toHaveLength(1)
    expect(sidebar().text()).not.toContain('Title S2')
    expect(tabTitles()).toEqual(['Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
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

    // Cancel, then Escape: nothing is removed.
    await wrapper.find('[data-test=remove-session]').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-session-text]').text()).toBe(
      "Remove \"Untitled\" from Alweice Hub? The conversation stays in work's own history; you can add it back later.",
    )
    await button('Cancel').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    await wrapper.find('[data-test=remove-session]').trigger('click')
    await settle()
    await wrapper.find('[role=dialog]').trigger('keydown', { key: 'Escape' })
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(deletes()).toHaveLength(0)

    // Remove.
    await wrapper.find('[data-test=remove-session]').trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove-session]').trigger('click')
    await settle()
    expect(deletes().map((c) => c.path)).toEqual(['/api/sessions/S1'])
    expect(deletes()[0]!.headers['Content-Type']).toBe('application/json')
    expect(sidebar().text()).not.toContain('Untitled')
    expect(tabTitles()).toEqual([])
    expect(router.currentRoute.value.path).toBe('/agents')

    // Already gone elsewhere (404): taken off all the same.
    await sidebar().find('[data-test=session]').trigger('click')
    await settle()
    await wrapper.find('[data-test=remove-session]').trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove-session]').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(sidebar().findAll('[data-test=session]')).toHaveLength(0)
    expect(tabTitles()).toEqual([])
  })
})
