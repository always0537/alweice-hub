import { beforeEach, describe, expect, it } from 'vitest'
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
  calls,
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
