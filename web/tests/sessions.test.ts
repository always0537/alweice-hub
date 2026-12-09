import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { effectScope, nextTick } from 'vue'
import { resetSession, session } from '../src/session'
import {
  closeTab,
  kindOf,
  openTab,
  reloadSessions,
  removeSessions,
  replaceSession,
  resetSessions,
  sessionsState,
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
    // The agent page stays one click away while sessions are open.
    expect(sidebar().find('[data-test=agents-link]').attributes('href')).toBe('/agents')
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
    signedInWith(sessionOf('S2', { title: '' }), sessionOf('S1', { agentName: 'job', cwd: '/x' }))
    await open('/agents')
    const rows = sidebar().findAll('[data-test=session]')
    expect(rows.map((r) => r.find('[data-test=session-title]').text())).toEqual([
      'Untitled',
      'Title S1',
    ])
    expect(rows[1]!.find('[data-test=session-agent]').text()).toBe('job')
    expect(rows[1]!.find('[data-test=session-cwd]').text()).toBe('/x')
    expect(sidebar().find('button').text()).toBe('Add existing session')
  })

  it('clicking the sidebar opens or switches tabs', async () => {
    signedInWith(sessionOf('S2'), sessionOf('S1'))
    await open('/agents')
    const rows = () => sidebar().findAll('[data-test=session]')
    await rows()[0]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
    expect(tabTitles()).toEqual(['Title S2'])
    await rows()[0]!.trigger('click')
    await settle()
    expect(tabTitles()).toEqual(['Title S2'])
    await rows()[1]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(tabTitles()).toEqual(['Title S2', 'Title S1'])

    // Closing the current tab goes to the last one left; the session stays in the sidebar.
    const closeS1 = wrapper.findAll('[data-test=tab]')[1]!.find('button')
    expect(closeS1.attributes('aria-label')).toBe('Close tab')
    await closeS1.trigger('click')
    await settle()
    expect(tabTitles()).toEqual(['Title S2'])
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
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
    // Not running: no field; below the conversation only Resume, which cannot be pressed.
    expect(shown.find('input').exists()).toBe(false)
    expect(shown.find('textarea').exists()).toBe(false)
    expect(shown.findAll('button').map((b) => b.text())).toEqual(['Remove', 'Copy', 'Resume'])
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
        session: sessionOf('S2', { title: 'Renamed', updatedAt: 400 }),
      },
    })
    await open('/sessions/S2')
    const titles = sidebar()
      .findAll('[data-test=session-title]')
      .map((t) => t.text())
    expect(titles).toEqual(['Title S3', 'Renamed', 'Title S1'])
    expect(tabTitles()).toEqual(['Renamed'])
  })

  it('a session removed elsewhere disappears when opened', async () => {
    signedInWith(sessionOf('S2'), sessionOf('S1'))
    answer('GET /api/sessions/S1/items', error(404, 'SESSION_NOT_FOUND', 'Session not found.'))
    await open('/sessions/S2')
    await sidebar().findAll('[data-test=session]')[1]!.trigger('click')
    await settle()
    expect(sidebar().findAll('[data-test=session]')).toHaveLength(1)
    expect(sidebar().text()).not.toContain('Title S1')
    expect(tabTitles()).toEqual(['Title S2'])
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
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
      'Remove "Untitled" from Alweice Hub? The conversation stays in work\'s own history; you can add it back later.',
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

describe('add existing', () => {
  const agentsReply = {
    status: 200,
    body: {
      agents: [
        agentOf('A1'),
        agentOf('A2', { name: 'off', status: 'not_signed_in' }),
        agentOf('A3', { name: 'gone', status: 'cli_not_found' }),
        agentOf('A4', { name: 'moved', status: 'dir_missing' }),
      ],
    },
  }
  const LIST = 'GET /api/agents/A1/existing-sessions?cwd=%2Fw'
  const found = (
    agentSessionId: string,
    title: string,
    updatedAt: number | null,
    added = false,
  ) => ({
    agentSessionId,
    title,
    updatedAt,
    added,
  })

  async function openDialog(...sessions: Session[]) {
    signedInWith(...sessions)
    answer('GET /api/agents', agentsReply)
    await open('/agents')
    await sidebar().find('[data-test=add-existing]').trigger('click')
    await settle()
    return wrapper.find('[role=dialog]')
  }

  async function listIn(folder: string) {
    await wrapper.find('#add-existing-folder').setValue(folder)
    await wrapper.find('[data-test=add-existing-form]').trigger('submit')
    await settle()
  }

  const dialogError = () => wrapper.find('[data-test=existing-error]').text()

  it('add existing: fields', async () => {
    const dialog = await openDialog()
    expect(dialog.find('h2').text()).toBe('Add existing session')
    expect(dialog.text()).toContain('Agent')
    expect(dialog.find('label[for=add-existing-folder]').text()).toBe('Working folder')
    expect(dialog.find('#add-existing-folder').attributes('placeholder')).toBe('Absolute path')
    expect(dialog.find('[data-test=list-existing]').text()).toBe('List sessions')
    expect(button('Close').exists()).toBe(true)

    const menu = wrapper.find('#add-existing-agent')
    expect(menu.text()).toContain('work')
    await menu.trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const options = wrapper.findAll('[role=option]')
    expect(options.map((o) => o.text())).toEqual([
      'work',
      'off (Not signed in)',
      'gone (CLI not found)',
      'moved (Folder missing)',
    ])
    expect(options.map((o) => o.attributes('aria-disabled'))).toEqual([
      undefined,
      'true',
      'true',
      'true',
    ])
    // Neither the keys nor the mouse pick a disabled agent.
    const list = wrapper.find('[role=listbox]')
    await list.trigger('keydown', { key: 'ArrowDown' })
    await list.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(wrapper.find('#add-existing-agent').text()).toContain('work')
    await wrapper.find('#add-existing-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    await wrapper.findAll('[role=option]')[1]!.trigger('mousedown')
    await settle()
    expect(wrapper.find('[role=listbox]').exists()).toBe(true)
    expect(wrapper.find('#add-existing-agent').text()).toContain('work')
    expect(wrapper.find('#add-existing-agent').text()).not.toContain('off')

    await button('Close').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
  })

  it('add existing: listing', async () => {
    answer(LIST, 'pending')
    await openDialog()
    await listIn('/w')
    const list = wrapper.find('[data-test=list-existing]')
    expect(list.text()).toBe('Listing…')
    expect(list.attributes('disabled')).toBeDefined()
    reload()

    answer(LIST, {
      status: 200,
      body: {
        sessions: [
          found('X1', 'First', 1765000000),
          found('X2', '', null),
          found('X3', 'Third', 1764000000, true),
        ],
      },
    })
    await openDialog()
    await listIn('/w')
    expect(wrapper.find('[data-test=list-existing]').text()).toBe('List sessions')
    const rows = wrapper.findAll('[data-test=existing-session]')
    expect(rows.map((r) => r.find('[data-test=existing-title]').text())).toEqual([
      'First',
      'Untitled',
      'Third',
    ])
    expect(rows[0]!.find('[data-test=existing-time]').text()).toBe(
      new Date(1765000000 * 1000).toLocaleString(),
    )
    expect(rows[1]!.find('[data-test=existing-time]').text()).toBe('')
    expect(rows[0]!.find('[data-test=existing-added]').exists()).toBe(false)
    expect(rows[2]!.find('[data-test=existing-added]').text()).toBe('Added')
    expect(rows[2]!.attributes('disabled')).toBeDefined()
    await rows[2]!.trigger('click')
    await settle()
    expect(calls.some((c) => c.path === '/api/sessions/import')).toBe(false)
  })

  it('add existing: empty and errors', async () => {
    answer('GET /api/agents/A1/existing-sessions?cwd=D%3A%5Cw%20x', {
      status: 200,
      body: { sessions: [] },
    })
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=relative',
      error(400, 'CWD_NOT_ABSOLUTE', "relative isn't an absolute path."),
    )
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=%2Fnope',
      error(400, 'CWD_NOT_FOUND', "/nope doesn't exist or isn't a folder."),
    )
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=%2Foff',
      error(409, 'AGENT_UNAVAILABLE', 'Run claude in a terminal to sign in'),
    )
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=%2Fgone',
      error(404, 'AGENT_NOT_FOUND', 'Agent not found.'),
    )
    answer(LIST, error(502, 'LIST_FAILED', 'No reply within 30 seconds.'))
    await openDialog()

    await listIn('D:\\w x')
    expect(wrapper.find('[data-test=no-existing]').text()).toBe(
      'No sessions found for work in D:\\w x.',
    )
    await listIn('relative')
    expect(dialogError()).toBe("relative isn't an absolute path.")
    expect(wrapper.find('[data-test=no-existing]').exists()).toBe(false)
    await listIn('/nope')
    expect(dialogError()).toBe("/nope doesn't exist or isn't a folder.")
    await listIn('/off')
    expect(dialogError()).toBe('Run claude in a terminal to sign in')
    await listIn('/gone')
    expect(dialogError()).toBe('Agent not found.')
    await listIn('/w')
    expect(dialogError()).toBe("Couldn't list sessions for work: No reply within 30 seconds.")
    expect(session.phase).toBe('ready')
  })

  it('add existing: import', async () => {
    answer(LIST, {
      status: 200,
      body: { sessions: [found('X1', 'First', 1765000000), found('X2', 'Second', 1764000000)] },
    })
    answer(
      'POST /api/sessions/import',
      error(409, 'ALREADY_ADDED', 'This session is already on the list.'),
      {
        status: 201,
        body: sessionOf('S9', { agentSessionId: 'X2', title: 'Second', updatedAt: 1766000000 }),
      },
    )
    answer('GET /api/sessions/S9/items', 'pending')
    await openDialog(sessionOf('S1'))
    await listIn('/w')

    // Refused: the message, and the dialog stays.
    await wrapper.findAll('[data-test=existing-session]')[0]!.trigger('click')
    await settle()
    expect(dialogError()).toBe('This session is already on the list.')
    expect(wrapper.find('[role=dialog]').exists()).toBe(true)

    await wrapper.findAll('[data-test=existing-session]')[1]!.trigger('click')
    await settle()
    const post = calls.filter((c) => c.path === '/api/sessions/import').at(-1)!
    expect(post.method).toBe('POST')
    expect(JSON.parse(post.body!)).toEqual({ agentId: 'A1', agentSessionId: 'X2', cwd: '/w' })
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(
      sidebar()
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['Second', 'Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
    expect(tabTitles()).toEqual(['Second'])
  })
})

describe('agent page', () => {
  it('agent page: removing an agent says how many sessions go', async () => {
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
    await open('/sessions/S1')
    await sidebar().findAll('[data-test=session]')[1]!.trigger('click')
    await settle()
    expect(tabTitles()).toEqual(['Title S1', 'Title S2'])
    await sidebar().findAll('[data-test=session]')[0]!.trigger('click')
    await settle()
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
      'Remove "job"? This only removes it from Alweice Hub; files in /h/.job are not touched. Its 1 session(s) will also be removed from the list.',
    )
    await button('Cancel').trigger('click')
    await settle()

    await rows()[0]!
      .findAll('button')
      .find((b) => b.text() === 'Remove')!
      .trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? This only removes it from Alweice Hub; files in /h/.claude are not touched. Its 2 session(s) will also be removed from the list.',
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
    expect(tabTitles()).toEqual(['Title S3'])
  })

  it('agent page: no sessions, no extra sentence', async () => {
    signedInWith()
    await open('/agents')
    await button('Remove').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? This only removes it from Alweice Hub; files in /h/.claude are not touched.',
    )
  })

  it('agent page: removing an agent that is already gone takes its sessions off', async () => {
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
    expect(tabTitles()).toEqual([])
    expect(sidebar().text()).toContain('Register an agent first.')
  })

  it('agent page: adding an agent refreshes the sidebar', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
    expect(sidebar().text()).toContain('Register an agent first.')
    answer('POST /api/agents', { status: 201, body: agentOf() })
    answer('GET /api/agents', { status: 200, body: { agents: [agentOf()] } })
    await wrapper.find('[data-test=add-agent]').trigger('click')
    await settle()
    await wrapper.find('#add-name').setValue('work')
    await wrapper.find('[data-test=add-form]').trigger('submit')
    await settle()
    expect(sidebar().text()).not.toContain('Register an agent first.')
    expect(sidebar().find('[data-test=no-sessions]').text()).toContain('No sessions yet.')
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
    expect(tabTitles()).toEqual(['Title S3'])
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

    // Removed in another window: off the list here too, and its tab closes.
    await send(ev(14, 'session.removed', 'S3'))
    expect(ids()).toEqual(['S4', 'S2', 'S1'])
    expect(tabTitles()).toEqual([])
    expect(router.currentRoute.value.path).toBe('/agents')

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
