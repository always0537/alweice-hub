import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { effectScope, nextTick, type EffectScope } from 'vue'
import { resetSession, session } from '../src/session'
import {
  addSession,
  kindOf,
  isShown,
  reloadSessions,
  removeSessions,
  replaceSession,
  replaceSessionFrom,
  resetSessions,
  sessionsState,
  startSeenReporter,
  shownSessions,
  STATUS_ORDER,
  statusOf,
  titleOf,
  watchSignIn,
} from '../src/sessions'
import type { BackgroundItem, Session } from '../src/api'
import { lockNow, markUnlocked } from '../src/lock'
import { promptDraftsOf, savePromptDraft } from '../src/promptDrafts'
import { closeDialog } from '../src/ui'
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

it('system prompts not saved yet stay while locked and go on signing out (PRD-65 V8)', async () => {
  answer('GET /api/auth/state', state(true, true))
  await open('/')
  savePromptDraft('local', 'A1', { text: 'x', base: null })
  lockNow()
  await settle()
  expect(promptDraftsOf('local').size).toBe(1)
  await markUnlocked()
  await settle()
  expect(promptDraftsOf('local').size).toBe(1)
  session.signedIn = false
  await settle()
  expect(promptDraftsOf('local').size).toBe(0)
})

describe('layout', () => {
  it('layout: sidebar and content', async () => {
    signedInWith()
    await open('/')
    expect(sidebar().attributes('aria-label')).toBe('Conversations')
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
    // The agent's settings folder is not shown.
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
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: { items: [], unavailable: true, session: sessionOf('S1'), pending: [], queued: [] },
    })
    await open('/sessions/S1')
    const shown = wrapper.find('[data-test=content]')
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
    // Its tab closes, back to S2's on its left.
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
    expect(empty()).toBe(false)
  })

  it('remove a session after confirming', async () => {
    signedInWith(sessionOf('S1', { title: '' }), sessionOf('S2'))
    answer('DELETE /api/sessions/S1', { status: 204 })
    await open('/sessions/S1')
    const deletes = () => calls.filter((c) => c.method === 'DELETE')
    // The sidebar card's × (the conversation area has none, PRD-07 decision 14).
    const removeOf = (id: string) =>
      sidebar()
        .findAll('li')
        .find((li) => li.find(`[href="/sessions/${id}"]`).exists())!
        .get('[data-test=delete-session]')

    // Escape: nothing is removed.
    await removeOf('S1').trigger('click')
    await settle()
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
    expect(router.currentRoute.value.path).toBe('/')
    expect(empty()).toBe(true)
  })
})

describe('agent settings', () => {
  it('agent settings: no sessions, no extra sentence', async () => {
    signedInWith()
    await open('/agents')
    await button('Remove').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? Removes only this entry from the Hub; the folder /h/.claude is left alone.',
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

    // Removed in another window: off the list here too, its tab closes and the area is empty.
    await send(ev(14, 'session.removed', 'S3'))
    expect(ids()).toEqual(['S4', 'S2', 'S1'])
    expect(router.currentRoute.value.path).toBe('/')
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
  /** A session as an older core sends it: without the marks, the folder and background work. */
  function older(s: Session): Session {
    const {
      attention: _a,
      pinnedAt: _p,
      lastSentAt: _l,
      folder: _f,
      background: _b,
      ...rest
    } = s
    return rest as Session
  }

  it('new fields default when the core leaves them out', async () => {
    const work: BackgroundItem[] = [
      { id: 'b1', kind: 'shell', description: '', startedAt: null },
      { id: 'a1', kind: 'subagent', description: 'wait', startedAt: 1796973435030 },
    ]
    await connected(older(sessionOf('S1', { cwd: 'D:\\w' })), sessionOf('S3', { background: work }))
    expect(of('S1')).toMatchObject({
      background: [],
      attention: null,
      pinnedAt: null,
      lastSentAt: null,
      folder: folderOf('D:\\w'),
    })

    // Sent: taken as it is, in its order.
    expect(of('S3').background).toEqual(work)

    await send(ev(11, 'session.added', 'S2', older(sessionOf('S2', { cwd: '/x' }))))
    expect(of('S2')).toMatchObject({
      background: [],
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

    // So is the background work.
    const background = [{ id: 'c1', kind: 'scheduled', description: 'tick', startedAt: null }]
    await send(ev(16, 'session.patch', 'S1', { background }))
    expect(of('S1').background).toEqual(background)

    // Keys that are not a session's fields are ignored.
    const now = { ...of('S1') }
    await send(ev(17, 'session.patch', 'S1', { bogus: 1 }))
    expect(of('S1')).toEqual(now)
    expect('bogus' in of('S1')).toBe(false)

    // A session not on the list: nothing changes.
    const list = JSON.stringify(sessionsState.sessions)
    await send(ev(18, 'session.patch', 'S9', { attention: 'done' }))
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

  it('background follows session.state', async () => {
    await connected(sessionOf('S1', { state: 'running' }), sessionOf('S2', { state: 'running' }))
    const work: BackgroundItem[] = [
      { id: 'br20o1b8d', kind: 'shell', description: 'Wait 30 seconds', startedAt: 1796973435030 },
    ]
    await send(
      ev(11, 'session.state', 'S1', {
        state: 'running',
        turnRunning: false,
        background: work,
        models: [],
        modes: [],
      }),
    )
    expect(of('S1').background).toEqual(work)
    expect(statusOf(of('S1'))).toBe('background')
    expect(of('S2').background).toEqual([])

    // An event without the field: none.
    await send(
      ev(12, 'session.state', 'S1', { state: 'running', turnRunning: false, models: [], modes: [] }),
    )
    expect(of('S1').background).toEqual([])
    expect(statusOf(of('S1'))).toBe('idle')
  })

  it('statusOf and titleOf', () => {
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
      scope.run(() => startSeenReporter())
    }
    const seens = () => calls.filter((c) => c.method === 'POST' && c.path.endsWith('/seen'))

    afterEach(() => {
      scope?.stop()
      scope = null
      setVisibility('visible')
    })

    it('statusOf has seven statuses', async () => {
      expect(STATUS_ORDER).toEqual([
        'waiting',
        'failed',
        'done',
        'working',
        'background',
        'idle',
        'ended',
      ])
      const status = (over: Partial<Session>, shown = false) =>
        statusOf(sessionOf('S1', over), shown)

      // Waiting comes first, whatever the attention and whether it is shown.
      expect(status({ state: 'waiting', attention: 'failed' })).toBe('waiting')
      expect(status({ state: 'waiting', attention: 'done' }, true)).toBe('waiting')
      // A result not seen yet, on a conversation not shown.
      expect(status({ state: 'ended', attention: 'failed' })).toBe('failed')
      expect(status({ state: 'running', turnRunning: true, attention: 'done' }, false)).toBe('done')
      expect(status({ state: 'running', attention: 'done' })).toBe('done')
      // Shown: seen, so it reads as its state.
      expect(status({ state: 'ended', attention: 'failed' }, true)).toBe('ended')
      expect(status({ state: 'running', turnRunning: true, attention: 'done' }, true)).toBe(
        'working',
      )
      expect(status({ state: 'running', attention: 'done' }, true)).toBe('idle')
      // No attention: the four as before.
      expect(status({ state: 'ended' })).toBe('ended')
      expect(status({ state: 'waiting' })).toBe('waiting')
      expect(status({ state: 'running', turnRunning: true })).toBe('working')
      expect(status({ state: 'running' })).toBe('idle')

      // Background work between turns; a turn under way is working with or without it.
      const work: BackgroundItem[] = [
        { id: 'a1', kind: 'subagent', description: '', startedAt: null },
      ]
      expect(status({ state: 'running', background: work })).toBe('background')
      expect(status({ state: 'running', turnRunning: true, background: work })).toBe('working')
      expect(status({ state: 'running', background: [] })).toBe('idle')
      expect(status({ state: 'running', background: undefined })).toBe('idle')
      // Waiting, a result not seen yet and ended come before it.
      expect(status({ state: 'waiting', background: work })).toBe('waiting')
      expect(status({ state: 'running', attention: 'done', background: work })).toBe('done')
      expect(status({ state: 'running', attention: 'done', background: work }, true)).toBe(
        'background',
      )
      expect(status({ state: 'ended', background: work })).toBe('ended')

      // Left out, it is whether it is shown now: none is until the reporter starts.
      const s1 = sessionOf('S1', { state: 'running', attention: 'done' })
      expect(shownSessions.value).toEqual([])
      expect(statusOf(s1)).toBe('done')
      answer('POST /api/sessions/S1/seen', { status: 204 })
      await connected(s1)
      await router.push('/sessions/S1')
      startReporter()
      expect(isShown('local', 'S1')).toBe(true)
      expect(statusOf(s1)).toBe('idle')
      expect(statusOf(sessionOf('S2', { attention: 'done' }))).toBe('done')
    })

    it('what is shown follows the route and the tab', async () => {
      await connected(sessionOf('S1'), sessionOf('S2'))
      await router.push('/sessions/S1')
      await settle()
      // Not started: nothing is open.
      expect(shownSessions.value).toEqual([])

      startReporter()
      expect(isShown('local', 'S1')).toBe(true)
      setVisibility('hidden')
      expect(shownSessions.value).toEqual([])
      setVisibility('visible')
      expect(isShown('local', 'S1')).toBe(true)
      await router.push('/')
      expect(shownSessions.value).toEqual([])
      await router.push('/sessions/S2')
      expect(isShown('local', 'S2')).toBe(true)

      // Stopped: back to none, and the tab no longer moves it.
      scope!.stop()
      expect(shownSessions.value).toEqual([])
      setVisibility('hidden')
      setVisibility('visible')
      await router.push('/sessions/S1')
      expect(shownSessions.value).toEqual([])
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

    /** Another machine `a` with these sessions on its list. */
    function answerBox(...sessions: Session[]) {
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
      answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
      answer('GET /api/machines/a/api/sessions', {
        status: 200,
        body: { sessions, seq: 3, run: 'Ra' },
      })
      answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
      answer('GET /api/machines/a/api/sessions/S1/items', 'pending')
    }

    it('a new account reads the list again', async () => {
      answerBox()
      await connected()
      // Which reads this machine's agents for itself.
      closeDialog()
      await settle()
      const reads = () =>
        calls
          .filter((c) => /\/api\/(sessions|agents)$/.test(c.path) && c.method === 'GET')
          .map((c) => c.path)
      const account = async (machine: string, seq: number) => {
        calls.length = 0
        await send({ machine, seq, type: 'agent.account', session: null, data: { agentId: 'A1' } })
        await settle()
      }
      await account('a', 50)
      expect(reads().sort()).toEqual([
        '/api/machines/a/api/agents',
        '/api/machines/a/api/sessions',
      ])
      await account('local', 51)
      expect(reads().sort()).toEqual(['/api/agents', '/api/sessions'])
      await account('gone', 52)
      expect(reads()).toEqual([])
    })

    it("another machine's conversation is seen on that machine (PRD-33)", async () => {
      answerBox(sessionOf('S1', { attention: 'done' }))
      answer('POST /api/machines/a/api/sessions/S1/seen', { status: 204 })
      await connected(sessionOf('S1'))
      startReporter()
      await router.push('/m/a/sessions/S1')
      await settle()
      expect(seens().map((c) => c.path)).toEqual(['/api/machines/a/api/sessions/S1/seen'])
      // Not this machine's S1.
      expect(isShown('local', 'S1')).toBe(false)
      expect(shownSessions.value).toEqual([{ machine: 'a', id: 'S1' }])
    })

    it('the conversation shown carries its machine (PRD-34)', async () => {
      answer('GET /api/sessions/S1/items', 'pending')
      answerBox(sessionOf('S1'))
      await connected(sessionOf('S1'))
      startReporter()
      const machine = () => shownSessions.value[0]?.machine ?? null
      await router.push('/m/a/sessions/S1')
      await settle()
      expect(machine()).toBe('a')
      expect(shownSessions.value).toEqual([{ machine: 'a', id: 'S1' }])
      await router.push('/sessions/S1')
      await settle()
      expect(machine()).toBe('local')
      expect(isShown('local', 'S1')).toBe(true)
      await router.push('/')
      await settle()
      expect(machine()).toBeNull()
      expect(shownSessions.value).toEqual([])

      await router.push('/m/a/sessions/S1')
      await settle()
      setVisibility('hidden')
      expect(machine()).toBeNull()
      setVisibility('visible')
      expect(machine()).toBe('a')
      lockNow()
      await settle()
      expect(machine()).toBeNull()
    })

    it('a locked tab does not mark seen', async () => {
      answer('POST /api/sessions/S1/seen', { status: 204 })
      await connected(sessionOf('S1', { attention: 'done' }), sessionOf('S2'))
      startReporter()
      lockNow()
      await settle()
      // In front, the address on a result not seen yet, but locked: nothing is seen.
      await router.push('/sessions/S1')
      await settle()
      expect(shownSessions.value).toEqual([])
      expect(seens()).toHaveLength(0)

      // Unlocked in the background: still not seen.
      setVisibility('hidden')
      answer('GET /api/auth/state', state(true, true))
      await markUnlocked()
      await settle()
      expect(seens()).toHaveLength(0)
      // In front again: seen.
      setVisibility('visible')
      await settle()
      expect(seens()).toHaveLength(1)
      expect(seens()[0]).toMatchObject({ path: '/api/sessions/S1/seen' })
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
