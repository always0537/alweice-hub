// Going back to an earlier conversation from another one (`/resume`, PRD-48): what is asked of the
// core, in what order, and which tabs are open after.
import { describe, expect, it, vi } from 'vitest'
import type { ItemsView, MachineView, Session } from '../src/api'
import { loadDraft, saveDraft } from '../src/draft'
import { openEarlier } from '../src/earlier'
import { resumeState, startResume } from '../src/resume'
import { sessionsOf } from '../src/sessions'
import { activeTab, tabs } from '../src/workspace/tabs'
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

const EMPTY = sessionOf('S1', { state: 'running', title: '' })
const EARLIER = sessionOf('S9', { agentSessionId: 'old' })
const RUNNING = { ...EARLIER, state: 'running' as const }
const IMPORT = 'POST /api/sessions/import'
const RESUME = 'POST /api/sessions/S9/resume'
const ok = (body: unknown) => ({ status: 200, body })

const viewOf = (session: Session, over: Partial<ItemsView> = {}) => ({
  items: [],
  unavailable: false,
  session,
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

/** Signed in, `current` running and shown with `view`, and `others` on the list. */
async function shows(current: Session, view: Partial<ItemsView> = {}, ...others: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', ok({ sessions: [current, ...others], seq: 0, run: 'R' }))
  answer('GET /api/sessions/S1/items', ok(viewOf(current, view)))
  answer('GET /api/sessions/S9/items', ok(viewOf(RUNNING)))
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
  calls.length = 0
}

const posts = () =>
  calls
    .filter((c) => c.method === 'POST' && c.path.startsWith('/api/sessions/'))
    .map((c) => [c.path.slice('/api/sessions/'.length), JSON.parse(c.body!)])
const shown = () => tabs.value.map((t) => (t.kind === 'session' ? t.id : t.path))
const active = () => (activeTab.value?.kind === 'session' ? activeTab.value.id : null)
const importBody = { agentId: 'A1', agentSessionId: 'old', cwd: '/w', session: 'S1' }
const listed = () => sessionsOf('local').sessions!.map((s) => s.id)
const has = (name: string) => wrapper.find(`[data-test=${name}]`).exists()

describe('openEarlier', () => {
  it('not on the list, from an empty one: added, resumed in its place, without waiting', async () => {
    await shows(EMPTY)
    const added = later()
    const resumed = later()
    answer(IMPORT, added.reply)
    answer(RESUME, resumed.reply)
    saveDraft('local/S1', '/resume old')
    const clearInput = vi.fn(() => {
      expect(posts()).toEqual([['import', importBody]])
      expect(loadDraft('local/S1')).toBeNull()
      expect(shown()).toEqual(['S1'])
    })
    const done = openEarlier('local', EMPTY, 'old', clearInput)
    await settle()
    // Nothing is cleared before it is on the list.
    expect(clearInput).not.toHaveBeenCalled()
    expect(loadDraft('local/S1')).toBe('/resume old')

    added.give({ status: 201, body: EARLIER })
    await done
    await settle()
    expect(clearInput).toHaveBeenCalledOnce()
    expect(posts()).toEqual([
      ['import', importBody],
      ['S9/resume', { replaces: 'S1' }],
    ])
    expect(resumeState('local', 'S9').resuming).toBe(true)
    expect(shown()).toEqual(['S9'])
    expect(active()).toBe('S9')

    resumed.give(ok(RUNNING))
    await settle()
    await vi.waitFor(() => expect(has('resumed-notice')).toBe(true))
    // Removing the empty one is the core's.
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
  })

  const item = { type: 'user' as const, text: 'hi' }
  const request = { requestId: 'r1', kind: 'permission' as const, title: 'Run', body: null, options: [] }
  it.each<[string, Partial<Session>, Partial<ItemsView>]>([
    ['content', {}, { items: [item] }],
    ['a title', { title: 'Mine' }, {}],
    ['a pin', { pinnedAt: 5 }, {}],
    ['a queued message', {}, { queued: [{ queueId: 'p1', text: 'x' }] }],
    ['a request', {}, { pending: [request] }],
    ['a history that cannot be read', {}, { unavailable: true }],
  ])('from one with %s: both stay', async (_, over, view) => {
    const current = { ...EMPTY, ...over }
    await shows(current, view)
    answer(IMPORT, { status: 201, body: EARLIER })
    answer(RESUME, 'pending')
    saveDraft('local/S1', '/resume')
    const clearInput = vi.fn(() => expect(shown()).toEqual(['S1']))
    await openEarlier('local', current, 'old', clearInput)
    await settle()
    expect(clearInput).toHaveBeenCalledOnce()
    expect(loadDraft('local/S1')).toBeNull()
    expect(posts().at(-1)).toEqual(['S9/resume', {}])
    expect(shown()).toEqual(['S1', 'S9'])
    expect(active()).toBe('S9')
  })

  it('a message sent while it is added: no longer empty', async () => {
    await shows(EMPTY)
    const added = later()
    answer(IMPORT, added.reply)
    answer(RESUME, 'pending')
    const done = openEarlier('local', EMPTY, 'old', () => {})
    lastSocket().serverSend({
      machine: 'local',
      seq: 6,
      type: 'session.user_message',
      session: 'S1',
      data: { queueId: 'p1', text: 'hi' },
    })
    added.give({ status: 201, body: EARLIER })
    await done
    await settle()
    expect(posts().at(-1)).toEqual(['S9/resume', {}])
    expect(shown()).toEqual(['S1', 'S9'])
  })

  it('on the list and ended: resumed and opened, not added', async () => {
    // The same id in another agent's history is another conversation.
    const other = sessionOf('S8', { agentId: 'A2', agentSessionId: 'old' })
    await shows(EMPTY, {}, other, EARLIER)
    answer(RESUME, 'pending')
    await openEarlier('local', EMPTY, 'old', () => {})
    await settle()
    expect(posts()).toEqual([['S9/resume', { replaces: 'S1' }]])
    expect(active()).toBe('S9')
  })

  it('running, from one with content: only opened', async () => {
    await shows(EMPTY, { items: [item] }, RUNNING)
    await openEarlier('local', EMPTY, 'old', () => {})
    await settle()
    expect(posts()).toEqual([])
    expect(shown()).toEqual(['S1', 'S9'])
    expect(active()).toBe('S9')
  })

  it('running, from an empty one: asked only for the core to remove that, and nothing is shown', async () => {
    await shows(EMPTY, {}, RUNNING)
    const resumed = later()
    answer(RESUME, resumed.reply)
    await openEarlier('local', EMPTY, 'old', () => {})
    await settle()
    expect(posts()).toEqual([['S9/resume', { replaces: 'S1' }]])
    expect(shown()).toEqual(['S9'])
    expect(resumeState('local', 'S9').resuming).toBe(false)
    resumed.give(ok(RUNNING))
    await settle()
    expect(has('resumed-notice')).toBe(false)
  })

  it('being resumed, from an empty one: asked again at once, and that failing is not shown', async () => {
    await shows(EMPTY, {}, EARLIER)
    const first = later()
    answer(RESUME, first.reply, error(424, 'AGENT_START_FAILED', 'boom'))
    void startResume('local', 'S9')
    await openEarlier('local', EMPTY, 'old', () => {})
    await settle()
    expect(posts()).toEqual([
      ['S9/resume', {}],
      ['S9/resume', { replaces: 'S1' }],
    ])
    expect(shown()).toEqual(['S9'])
    // As the first one has it.
    expect(resumeState('local', 'S9')).toEqual({ resuming: true, error: '' })
    first.give(ok(RUNNING))
    await settle()
    expect(resumeState('local', 'S9')).toEqual({ resuming: false, error: '' })
    await vi.waitFor(() => expect(has('resumed-notice')).toBe(true))
  })

  it('added by another window meanwhile: found on the list read again', async () => {
    await shows(EMPTY)
    answer(IMPORT, error(409, 'ALREADY_ADDED', 'Already added.'))
    answer('GET /api/sessions', ok({ sessions: [EMPTY, EARLIER], seq: 6, run: 'R' }))
    answer(RESUME, 'pending')
    await openEarlier('local', EMPTY, 'old', () => {})
    await settle()
    expect(posts().at(-1)).toEqual(['S9/resume', { replaces: 'S1' }])
    expect(active()).toBe('S9')
  })

  it.each([
    ['SESSION_NOT_IN_FOLDER', error(404, 'SESSION_NOT_IN_FOLDER', 'Not there.')],
    ['LIST_FAILED', error(424, 'LIST_FAILED', 'boom')],
    // Not on the list read again either.
    ['ALREADY_ADDED', error(409, 'ALREADY_ADDED', 'Already added.')],
  ])('refused with %s: thrown, and nothing changes', async (code, reply) => {
    await shows(EMPTY)
    answer(IMPORT, reply)
    saveDraft('local/S1', '/resume')
    const clearInput = vi.fn()
    await expect(openEarlier('local', EMPTY, 'old', clearInput)).rejects.toMatchObject({ code })
    await settle()
    expect(clearInput).not.toHaveBeenCalled()
    expect(loadDraft('local/S1')).toBe('/resume')
    expect(posts()).toEqual([['import', importBody]])
    expect(shown()).toEqual(['S1'])
    expect(listed()).toEqual(['S1'])
  })

  it('on another machine: everything goes through it', async () => {
    const box = { id: 'a', name: 'box', state: 'connected', compatible: true, actions: [], warnings: [] }
    const at = '/api/machines/a/api/sessions'
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/machines', ok({ machines: [box as unknown as MachineView], configHosts: [] }))
    answer(`GET ${at}`, ok({ sessions: [EMPTY], seq: 0, run: 'A' }))
    answer('GET /api/machines/a/api/agents', ok({ agents: [] }))
    answer('GET /api/machines/a/api/quotas', ok({ seq: 0, quotas: [] }))
    answer('GET /api/machines/a/api/commands', ok({ commands: [] }))
    answer(`GET ${at}/S1/items`, ok(viewOf(EMPTY)))
    answer(`POST ${at}/import`, { status: 201, body: EARLIER })
    answer(`POST ${at}/S9/resume`, 'pending')
    await open('/m/a/sessions/S1')
    calls.length = 0
    await openEarlier('a', EMPTY, 'old', () => {})
    await settle()
    expect(calls.filter((c) => c.method === 'POST' && c.path.includes('sessions')).map((c) => c.path)).toEqual([
      `${at}/import`,
      `${at}/S9/resume`,
    ])
    expect(activeTab.value).toMatchObject({ machine: 'a', id: 'S9' })
  })
})
