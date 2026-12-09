import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { effectScope, nextTick } from 'vue'
import { session } from '../src/session'
import {
  closeTab,
  openTab,
  removeSessions,
  replaceSession,
  sessionsState,
  watchSignIn,
} from '../src/sessions'
import { answer, calls, sessionOf, useFakeCore } from './harness'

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
