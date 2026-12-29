import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  answerRequest,
  cancelQueued,
  ApiError,
  createSession,
  deleteSession,
  endSession,
  interruptSession,
  getAuthState,
  getCommands,
  getItems,
  postActivity,
  postLock,
  unlock,
  importSession,
  listAgents,
  listExisting,
  listRecentFolders,
  listSessions,
  markSeen,
  removeAgent,
  renameSession,
  resumeSession,
  sendCommand,
  sendNow,
  sendPrompt,
  setEffort,
  setMode,
  setModel,
  setPinned,
  stopBackgroundTask,
  TIMEOUT_MS,
  SLOW_TIMEOUT_MS,
  acceptHostKey,
  addMachine,
  cancelAddJob,
  probeTarget,
  connectMachine,
  probeHostKey,
  redeployMachine,
  removeMachine,
  renameMachine,
  Unreachable,
  addAgent,
  getPicture,
  getPushKey,
  listDevices,
  listDirs,
  listMachines,
  login,
  request,
  type MachineView,
  page,
  PROXY_RELOAD_GAP_MS,
  reloadForProxy,
} from '../src/api'
import { texts } from '../src/texts'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { sessionsState } from '../src/sessions'
import { answer, calls, COMPACT, error, sessionOf, useFakeCore } from './harness'

useFakeCore()

const S1 = {
  id: 'S1',
  agentId: 'A1',
  agentName: 'work',
  kindName: 'Claude Code',
  agentSessionId: 'abc',
  cwd: '/w',
  title: 'Hello',
  updatedAt: 1765000000,
}

describe('request', () => {
  it('request: a 424 is an API error, from this machine and another', async () => {
    session.phase = 'ready'
    for (const [machine, path] of [
      ['local', 'GET /api/sessions'],
      ['a', 'GET /api/machines/a/api/sessions'],
    ] as const) {
      answer(path, error(424, 'LIST_FAILED', 'x'))
      const e = await listSessions(machine).catch((e) => e)
      expect(e).toBeInstanceOf(ApiError)
      expect(e).toMatchObject({ status: 424, code: 'LIST_FAILED', message: 'x' })
      expect(session.phase).toBe('ready')
    }
  })

  it('request: 502 and 503 with an error body are API errors', async () => {
    session.phase = 'ready'
    answer('GET /api/sessions', error(502, 'LIST_FAILED', 'x'))
    const e502 = await listSessions().catch((e) => e)
    expect(e502).toBeInstanceOf(ApiError)
    expect(e502).toMatchObject({ status: 502, code: 'LIST_FAILED', message: 'x' })
    expect(session.phase).toBe('ready')

    answer('GET /api/sessions', error(503, 'BUSY', 'y'))
    const e503 = await listSessions().catch((e) => e)
    expect(e503).toBeInstanceOf(ApiError)
    expect(e503).toMatchObject({ status: 503, code: 'BUSY', message: 'y' })
    expect(session.phase).toBe('ready')

    answer('GET /api/sessions', error(500, 'INTERNAL', 'z'))
    await expect(listSessions()).rejects.toBeInstanceOf(Unreachable)
    expect(session.phase).toBe('unreachable')

    session.phase = 'ready'
    answer('GET /api/sessions', { status: 502 })
    await expect(listSessions()).rejects.toBeInstanceOf(Unreachable)
    expect(session.phase).toBe('unreachable')
  })

  it("getItems quiet: no Can't reach for a 5xx; other errors as before", async () => {
    for (const reply of [error(500, 'INTERNAL', 'z'), { status: 502 }]) {
      session.phase = 'ready'
      answer('GET /api/sessions/S1/items', reply)
      await expect(getItems('S1', { quiet: true })).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('ready')
    }

    session.phase = 'ready'
    answer('GET /api/sessions/S1/items', error(424, 'AGENT_ERROR', 'x'))
    const e424 = await getItems('S1', { quiet: true }).catch((e) => e)
    expect(e424).toBeInstanceOf(ApiError)
    expect(e424).toMatchObject({ status: 424, code: 'AGENT_ERROR' })
    expect(session.phase).toBe('ready')

    answer('GET /api/sessions/S1/items', error(404, 'NOT_FOUND', 'gone'))
    const e404 = await getItems('S1', { quiet: true }).catch((e) => e)
    expect(e404).toBeInstanceOf(ApiError)
    expect(e404).toMatchObject({ status: 404, code: 'NOT_FOUND' })
    expect(session.phase).toBe('ready')

    // Without `quiet`, a 5xx still shows "Can't reach".
    answer('GET /api/sessions/S1/items', error(500, 'INTERNAL', 'z'))
    await expect(getItems('S1')).rejects.toBeInstanceOf(Unreachable)
    expect(session.phase).toBe('unreachable')
  })

  describe('timeouts', () => {
    afterEach(() => {
      vi.useRealTimers()
    })

    /** Whether `p` has settled after the timers moved `ms` on. */
    async function settledAfter(p: Promise<unknown>, ms: number): Promise<boolean> {
      let settled = false
      p.then(
        () => (settled = true),
        () => (settled = true),
      )
      await vi.advanceTimersByTimeAsync(ms)
      return settled
    }

    it('request: times out after 10 or 40 seconds', async () => {
      vi.useFakeTimers()
      session.phase = 'ready'
      answer('GET /api/agents', 'pending')
      const plain = listAgents()
      plain.catch(() => {})
      expect(await settledAfter(plain, 9_999)).toBe(false)
      expect(await settledAfter(plain, 1)).toBe(true)
      await expect(plain).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('unreachable')

      answer('GET /api/sessions/S1/items', 'pending')
      answer('GET /api/agents/A1/existing-sessions?cwd=%2Fw', 'pending')
      answer('POST /api/sessions/import', 'pending')
      for (const call of [
        () => getItems('S1'),
        () => listExisting('A1', '/w'),
        () => importSession('A1', 'abc', '/w'),
      ]) {
        session.phase = 'ready'
        const slow = call()
        slow.catch(() => {})
        expect(await settledAfter(slow, 10_000)).toBe(false)
        expect(session.phase).toBe('ready')
        expect(await settledAfter(slow, 29_999)).toBe(false)
        expect(await settledAfter(slow, 1)).toBe(true)
        await expect(slow).rejects.toBeInstanceOf(Unreachable)
        expect(session.phase).toBe('unreachable')
      }
    })

    it("getItems quiet: no Can't reach for a network error or a timeout", async () => {
      session.phase = 'ready'
      answer('GET /api/sessions/S1/items', 'network-error')
      await expect(getItems('S1', { quiet: true })).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('ready')
      // Without `quiet`, as before.
      await expect(getItems('S1')).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('unreachable')

      vi.useFakeTimers()
      session.phase = 'ready'
      answer('GET /api/sessions/S1/items', 'pending')
      const p = getItems('S1', { quiet: true })
      p.catch(() => {})
      expect(await settledAfter(p, 39_999)).toBe(false)
      expect(await settledAfter(p, 1)).toBe(true)
      await expect(p).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('ready')
    })

    it('listRecentFolders is quiet', async () => {
      const path = 'GET /api/agents/A1/recent-folders'
      for (const reply of [error(500, 'INTERNAL', 'x'), 'network-error' as const]) {
        session.phase = 'ready'
        answer(path, reply)
        await expect(listRecentFolders('A1')).rejects.toBeInstanceOf(Unreachable)
        expect(session.phase).toBe('ready')
      }

      session.phase = 'ready'
      answer(path, error(404, 'AGENT_NOT_FOUND', 'Agent not found.'))
      const gone = await listRecentFolders('A1').catch((e: unknown) => e)
      expect(gone).toBeInstanceOf(ApiError)
      expect(gone).toMatchObject({ status: 404, code: 'AGENT_NOT_FOUND' })
      expect(session.phase).toBe('ready')

      vi.useFakeTimers()
      answer(path, 'pending')
      const p = listRecentFolders('A1')
      p.catch(() => {})
      expect(await settledAfter(p, 9_999)).toBe(false)
      expect(await settledAfter(p, 1)).toBe(true)
      await expect(p).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('ready')
    })
  })
})

describe('a body sent as it is (PRD-40)', () => {
  it('goes as an upload does, and only when asked to', async () => {
    answer('PUT /api/x', { status: 200, body: {} })
    await request('PUT', '/api/x', '{"a":"中"}', TIMEOUT_MS, { raw: true })
    expect(calls.at(-1)).toMatchObject({
      headers: {
        'X-Requested-With': 'XMLHttpRequest',
        'Content-Type': 'application/octet-stream',
        'X-Alweice-Upload': '1',
      },
      body: '{"a":"中"}',
    })
    await request('PUT', '/api/x', { a: '中' })
    expect(calls.at(-1)!.headers).toEqual({
      'X-Requested-With': 'XMLHttpRequest',
      'Content-Type': 'application/json',
    })
    expect(calls.at(-1)!.body).toBe('{"a":"中"}')
  })

  it('an error says what it is about when the core does', async () => {
    answer(
      'PUT /api/x',
      { status: 400, body: { error: { code: 'UNENCODABLE', message: 'm', detail: '😀' } } },
      error(400, 'BAD_REQUEST', 'm'),
    )
    expect(await request('PUT', '/api/x').catch((e) => e)).toMatchObject({
      code: 'UNENCODABLE',
      detail: '😀',
    })
    const plain = await request('PUT', '/api/x').catch((e) => e)
    expect(plain).toMatchObject({ code: 'BAD_REQUEST' })
    expect(plain.detail).toBeUndefined()
  })
})

describe('a locked device (PRD-27)', () => {
  it('a 423 locks the page', async () => {
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/sessions', error(423, 'LOCKED', 'The Hub is locked.'))
    const e = await listSessions().catch((e) => e)
    expect(e).toBeInstanceOf(ApiError)
    expect(e).toMatchObject({ status: 423, code: 'LOCKED', message: 'The Hub is locked.' })
    expect(lockState.locked).toBe(true)
    // Neither signed out nor "Can't reach".
    expect(session.signedIn).toBe(true)
    expect(session.signedOutNotice).toBe(null)
    expect(session.phase).toBe('ready')
  })

  it('a 401 UNLOCK_SIGNED_OUT signs out with its own notice', async () => {
    session.phase = 'ready'
    session.signedIn = true
    answer(
      'POST /api/unlock',
      error(401, 'UNLOCK_SIGNED_OUT', "Too many wrong passwords. You've been signed out."),
    )
    const e = await unlock('pw').catch((e) => e)
    expect(e).toMatchObject({ status: 401, code: 'UNLOCK_SIGNED_OUT' })
    expect(session.signedIn).toBe(false)
    expect(session.signedOutNotice).toBe('tooManyAttempts')
  })

  it('other 401s sign out with the usual notice; a wrong password does not', async () => {
    session.phase = 'ready'
    session.signedIn = true
    answer('POST /api/unlock', error(401, 'WRONG_PASSWORD', 'Wrong password. 4 attempts left.'))
    await expect(unlock('pw')).rejects.toMatchObject({ code: 'WRONG_PASSWORD' })
    expect(session.signedIn).toBe(true)
    expect(session.signedOutNotice).toBe(null)

    answer('GET /api/sessions', error(401, 'UNAUTHORIZED', 'Sign in first.'))
    await expect(listSessions()).rejects.toBeInstanceOf(ApiError)
    expect(session.signedIn).toBe(false)
    expect(session.signedOutNotice).toBe('signedOut')
  })

  it('lock calls are quiet', async () => {
    session.phase = 'ready'
    answer('POST /api/unlock', { status: 204 })
    await unlock('pw')
    expect(calls.at(-1)).toMatchObject({
      method: 'POST',
      path: '/api/unlock',
      body: JSON.stringify({ password: 'pw' }),
    })

    await postActivity()
    expect(calls.at(-1)).toMatchObject({ method: 'POST', path: '/api/activity', body: undefined })
    await postLock({ keepalive: true })
    expect(calls.at(-1)).toMatchObject({ method: 'POST', path: '/api/lock', body: undefined })
    const init = vi.mocked(fetch).mock.calls.at(-1)![1]!
    expect(init.keepalive).toBe(true)

    // Not reaching the core: no "Can't reach"; the reports are dropped.
    answer('POST /api/activity', 'network-error')
    answer('POST /api/lock', 'network-error')
    answer('POST /api/unlock', 'network-error')
    answer('GET /api/auth/state', 'network-error')
    await postActivity()
    await postLock()
    await expect(unlock('pw')).rejects.toBeInstanceOf(Unreachable)
    await expect(getAuthState({ quiet: true })).rejects.toBeInstanceOf(Unreachable)
    expect(session.phase).toBe('ready')
  })
})

describe('session calls', () => {
  it('session calls', async () => {
    answer('GET /api/sessions', { status: 200, body: { sessions: [S1], seq: 3, run: 'R' } })
    expect(await listSessions()).toEqual({ sessions: [S1], seq: 3, run: 'R' })
    expect(calls.at(-1)).toMatchObject({ method: 'GET', path: '/api/sessions' })

    const view = { items: [{ type: 'user', text: 'hi' }], unavailable: false, session: S1 }
    answer('GET /api/sessions/S1/items', { status: 200, body: view })
    expect(await getItems('S1')).toEqual(view)
    expect(calls.at(-1)).toMatchObject({ method: 'GET', path: '/api/sessions/S1/items' })

    answer('DELETE /api/sessions/S1', { status: 204 })
    await deleteSession('S1')
    const del = calls.at(-1)!
    expect(del).toMatchObject({ method: 'DELETE', path: '/api/sessions/S1' })
    expect(del.headers['Content-Type']).toBe('application/json')

    const found = [{ agentSessionId: 'abc', title: '', updatedAt: null, added: false }]
    answer('GET /api/agents/A1/existing-sessions?cwd=D%3A%5Cw%20x', {
      status: 200,
      body: { sessions: found },
    })
    expect(await listExisting('A1', 'D:\\w x')).toEqual(found)
    expect(calls.at(-1)).toMatchObject({
      method: 'GET',
      path: '/api/agents/A1/existing-sessions?cwd=D%3A%5Cw%20x',
    })

    answer('POST /api/sessions/import', { status: 201, body: S1 })
    expect(await importSession('A1', 'abc', '/w')).toEqual(S1)
    const post = calls.at(-1)!
    expect(post).toMatchObject({ method: 'POST', path: '/api/sessions/import' })
    expect(post.headers['Content-Type']).toBe('application/json')
    expect(JSON.parse(post.body!)).toEqual({ agentId: 'A1', agentSessionId: 'abc', cwd: '/w' })

    // With the conversation whose agent the core can ask.
    answer('GET /api/agents/A1/existing-sessions?cwd=%2Fw&session=S1', {
      status: 200,
      body: { sessions: found },
    })
    expect(await listExisting('A1', '/w', 'local', 'S1')).toEqual(found)
    await importSession('A1', 'abc', '/w', 'local', 'S1')
    expect(JSON.parse(calls.at(-1)!.body!)).toEqual({
      agentId: 'A1',
      agentSessionId: 'abc',
      cwd: '/w',
      session: 'S1',
    })
  })

  it('listRecentFolders reads the paths', async () => {
    answer('GET /api/agents/A1/recent-folders', {
      status: 200,
      body: { folders: [{ path: 'D:\\w' }, { path: '/x' }] },
    })
    expect(await listRecentFolders('A1')).toEqual([
      { path: 'D:\\w', used: 0 },
      { path: '/x', used: 0 },
    ])
    expect(calls.at(-1)).toMatchObject({ method: 'GET', path: '/api/agents/A1/recent-folders' })
    answer('GET /api/agents/A1/recent-folders', {
      status: 200,
      body: { folders: [{ path: '/y', used: 412 }] },
    })
    expect(await listRecentFolders('A1')).toEqual([{ path: '/y', used: 412 }])

    answer('GET /api/agents/A%201/recent-folders', { status: 200, body: { folders: [] } })
    expect(await listRecentFolders('A 1')).toEqual([])
    expect(calls.at(-1)!.path).toBe('/api/agents/A%201/recent-folders')

    answer('GET /api/machines/a/api/agents/A1/recent-folders', {
      status: 200,
      body: { folders: [{ path: '/home/u' }] },
    })
    expect(await listRecentFolders('A1', 'a')).toEqual([{ path: '/home/u', used: 0 }])
    expect(calls.at(-1)!.path).toBe('/api/machines/a/api/agents/A1/recent-folders')
  })

  it('pin and seen calls', async () => {
    vi.useFakeTimers()
    try {
      session.phase = 'ready'
      sessionsState.sessions = [sessionOf('S1')]
      const pinned = sessionOf('S1', { pinnedAt: 1800000123 })
      answer('PUT /api/sessions/S1/pin', { status: 200, body: pinned })
      expect(await setPinned('S1', true)).toEqual(pinned)
      const pin = calls.at(-1)!
      expect(pin).toMatchObject({ method: 'PUT', path: '/api/sessions/S1/pin' })
      expect(pin.headers['Content-Type']).toBe('application/json')
      expect(JSON.parse(pin.body!)).toEqual({ pinned: true })
      // The list waits for the core's session.patch.
      expect(sessionsState.sessions).toEqual([sessionOf('S1')])

      answer('PUT /api/sessions/S1/pin', error(404, 'SESSION_NOT_FOUND', 'gone'))
      const missing = setPinned('S1', false)
      await expect(missing).rejects.toBeInstanceOf(ApiError)
      await expect(missing).rejects.toMatchObject({ status: 404, code: 'SESSION_NOT_FOUND' })
      expect(JSON.parse(calls.at(-1)!.body!)).toEqual({ pinned: false })

      answer('POST /api/sessions/S1/seen', { status: 204 })
      await expect(markSeen('S1')).resolves.toBeUndefined()
      const seen = calls.at(-1)!
      expect(seen).toMatchObject({ method: 'POST', path: '/api/sessions/S1/seen' })
      expect(seen.headers['Content-Type']).toBe('application/json')
      expect(JSON.parse(seen.body!)).toEqual({})
      // Sent on even when the page is left right after (a full navigation or a reload).
      const seenInit = vi.mocked(fetch).mock.calls.at(-1)![1]!
      expect(seenInit.keepalive).toBe(true)
      // Other requests are not kept alive.
      const pinInit = vi.mocked(fetch).mock.calls.find(([p]) => p === '/api/sessions/S1/pin')![1]!
      expect(pinInit.keepalive).toBeUndefined()

      answer('POST /api/sessions/S1/seen', error(404, 'SESSION_NOT_FOUND', 'gone'))
      await expect(markSeen('S1')).resolves.toBeUndefined()

      // Both give up after TIMEOUT_MS.
      answer('PUT /api/sessions/S1/pin', 'pending')
      const slowPin = setPinned('S1', true)
      slowPin.catch(() => {})
      answer('POST /api/sessions/S1/seen', 'pending')
      const slowSeen = markSeen('S1')
      let seenDone = false
      void slowSeen.then(() => (seenDone = true))
      await vi.advanceTimersByTimeAsync(TIMEOUT_MS - 1)
      expect(seenDone).toBe(false)
      expect(session.phase).toBe('ready')
      await vi.advanceTimersByTimeAsync(1)
      await expect(slowPin).rejects.toBeInstanceOf(Unreachable)
      expect(seenDone).toBe(true)
    } finally {
      vi.useRealTimers()
    }
  })

  it('rename call', async () => {
    session.phase = 'ready'
    sessionsState.sessions = [sessionOf('S1')]
    const renamed = sessionOf('S1', { title: 'x' })
    answer('PUT /api/sessions/S1/title', { status: 200, body: renamed })
    expect(await renameSession('S1', 'x')).toEqual(renamed)
    const put = calls.at(-1)!
    expect(put).toMatchObject({ method: 'PUT', path: '/api/sessions/S1/title' })
    expect(put.headers['Content-Type']).toBe('application/json')
    expect(JSON.parse(put.body!)).toEqual({ title: 'x' })
    // The list waits for the core's session.updated.
    expect(sessionsState.sessions).toEqual([sessionOf('S1')])

    answer(
      'PUT /api/sessions/S1/title',
      error(400, 'BAD_REQUEST', 'The name can be at most 200 characters.'),
    )
    const refused = renameSession('S1', 'x')
    await expect(refused).rejects.toBeInstanceOf(ApiError)
    await expect(refused).rejects.toMatchObject({
      status: 400,
      message: 'The name can be at most 200 characters.',
    })

    answer('PUT /api/sessions/S1/title', 'network-error')
    await expect(renameSession('S1', 'x')).rejects.toBeInstanceOf(Unreachable)
  })
})

describe('chat calls', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('chat calls use the right paths and timeouts', async () => {
    const S = { ...S1, id: 'S/1' }
    const P = '/api/sessions/S%2F1'
    const last = () => {
      const c = calls.at(-1)!
      expect(c.headers['Content-Type']).toBe(c.method === 'GET' ? undefined : 'application/json')
      return { method: c.method, path: c.path, body: c.body && JSON.parse(c.body) }
    }

    answer('GET /api/sessions', { status: 200, body: { sessions: [S], seq: 12, run: 'R1' } })
    expect(await listSessions()).toEqual({ sessions: [S], seq: 12, run: 'R1' })

    answer('POST /api/sessions', { status: 201, body: S })
    expect(await createSession('A/1', 'D:\\w', ' hi ')).toEqual(S)
    expect(last()).toEqual({
      method: 'POST',
      path: '/api/sessions',
      body: { agentId: 'A/1', cwd: 'D:\\w', text: ' hi ' },
    })

    answer(`POST ${P}/prompts`, { status: 202, body: { queueId: 'p2' } })
    expect(await sendPrompt('S/1', 'more\n')).toBe('p2')
    expect(last()).toEqual({ method: 'POST', path: `${P}/prompts`, body: { text: 'more\n' } })

    answer(`POST ${P}/send-now`, { status: 202, body: {} })
    await sendNow('S/1')
    expect(last()).toEqual({ method: 'POST', path: `${P}/send-now`, body: {} })

    answer(`POST ${P}/interrupt`, { status: 202, body: {} })
    await interruptSession('S/1')
    expect(last()).toEqual({ method: 'POST', path: `${P}/interrupt`, body: {} })

    answer(`POST ${P}/background/b%2F1/stop`, { status: 202, body: {} })
    await stopBackgroundTask('S/1', 'b/1')
    expect(last()).toEqual({ method: 'POST', path: `${P}/background/b%2F1/stop`, body: {} })
    answer(
      `POST ${P}/background/b%2F1/stop`,
      error(409, 'TASK_NOT_STOPPABLE', "This work can't be stopped."),
    )
    const refused = await stopBackgroundTask('S/1', 'b/1').catch((e: unknown) => e)
    expect(refused).toBeInstanceOf(ApiError)
    expect(refused).toMatchObject({
      status: 409,
      code: 'TASK_NOT_STOPPABLE',
      message: "This work can't be stopped.",
    })

    answer(`POST ${P}/requests/g1-q%2F1`, { status: 204 })
    await answerRequest('S/1', 'g1-q/1', { optionId: 'o1' })
    expect(last()).toEqual({
      method: 'POST',
      path: `${P}/requests/g1-q%2F1`,
      body: { optionId: 'o1' },
    })
    await answerRequest('S/1', 'g1-q/1', { answers: { '0': ['1'] } })
    expect(last().body).toEqual({ answers: { '0': ['1'] } })

    answer(`PUT ${P}/model`, { status: 200, body: { model: 'big' } })
    expect(await setModel('S/1', 'big')).toBe('big')
    expect(last()).toEqual({ method: 'PUT', path: `${P}/model`, body: { model: 'big' } })

    answer(`PUT ${P}/mode`, { status: 200, body: { mode: 'plan' } })
    expect(await setMode('S/1', 'plan')).toBe('plan')
    expect(last()).toEqual({ method: 'PUT', path: `${P}/mode`, body: { mode: 'plan' } })

    answer(`PUT ${P}/effort`, { status: 200, body: { effort: 'high' } })
    expect(await setEffort('S/1', 'high')).toBe('high')
    expect(last()).toEqual({ method: 'PUT', path: `${P}/effort`, body: { effort: 'high' } })

    answer(`POST ${P}/end`, { status: 202, body: {} })
    await endSession('S/1')
    expect(last()).toEqual({ method: 'POST', path: `${P}/end`, body: {} })

    answer(`POST ${P}/resume`, { status: 200, body: S })
    expect(await resumeSession('S/1')).toEqual(S)
    expect(last()).toEqual({ method: 'POST', path: `${P}/resume`, body: {} })
    await resumeSession('S/1', 'local', 'S2')
    expect(last()).toEqual({ method: 'POST', path: `${P}/resume`, body: { replaces: 'S2' } })

    // How long each may take before the core counts as unreachable.
    vi.useFakeTimers()
    async function timesOutAfter(call: () => Promise<unknown>, ms: number) {
      session.phase = 'ready'
      let settled = false
      const p = call()
      p.then(
        () => (settled = true),
        () => (settled = true),
      )
      await vi.advanceTimersByTimeAsync(ms - 100)
      expect(settled).toBe(false)
      await vi.advanceTimersByTimeAsync(100)
      expect(settled).toBe(true)
      await expect(p).rejects.toBeInstanceOf(Unreachable)
    }
    for (const key of [
      'POST /api/sessions',
      `POST ${P}/prompts`,
      `POST ${P}/send-now`,
      `POST ${P}/interrupt`,
      `POST ${P}/background/b%2F1/stop`,
      `PUT ${P}/model`,
      `PUT ${P}/mode`,
      `PUT ${P}/effort`,
      `POST ${P}/end`,
      `POST ${P}/resume`,
      `DELETE ${P}`,
      'DELETE /api/agents/A%2F1',
    ]) {
      answer(key, 'pending')
    }
    await timesOutAfter(() => createSession('A/1', '/w', 'x'), 40_000)
    await timesOutAfter(() => resumeSession('S/1'), 40_000)
    await timesOutAfter(() => sendNow('S/1'), 40_000)
    await timesOutAfter(() => deleteSession('S/1'), 60_000)
    await timesOutAfter(() => removeAgent('A/1'), 60_000)
    await timesOutAfter(() => sendPrompt('S/1', 'x'), 10_000)
    await timesOutAfter(() => interruptSession('S/1'), 10_000)
    await timesOutAfter(() => stopBackgroundTask('S/1', 'b/1'), 10_000)
    await timesOutAfter(() => setModel('S/1', 'x'), 10_000)
    await timesOutAfter(() => setMode('S/1', 'x'), 10_000)
    await timesOutAfter(() => setEffort('S/1', 'x'), 10_000)
    await timesOutAfter(() => endSession('S/1'), 10_000)
  })
})

describe('command calls', () => {
  it('command calls', async () => {
    const last = () => {
      const c = calls.at(-1)!
      expect(c.headers['Content-Type']).toBe(c.method === 'GET' ? undefined : 'application/json')
      return { method: c.method, path: c.path, body: c.body && JSON.parse(c.body) }
    }

    answer('GET /api/commands', { status: 200, body: { commands: [COMPACT] } })
    expect(await getCommands()).toEqual([COMPACT])
    expect(last()).toEqual({ method: 'GET', path: '/api/commands', body: undefined })

    answer('POST /api/sessions/S1/commands', { status: 202, body: { queueId: 'p7' } })
    expect(await sendCommand('S1', { name: 'compact', args: 'x' })).toBe('p7')
    expect(last()).toEqual({
      method: 'POST',
      path: '/api/sessions/S1/commands',
      body: { name: 'compact', args: 'x' },
    })
    // No args: no args key.
    await sendCommand('S1', { name: 'compact' })
    expect(calls.at(-1)!.body).toBe('{"name":"compact"}')

    answer('DELETE /api/sessions/S1/queue/p3', { status: 204 })
    await expect(cancelQueued('S1', 'p3')).resolves.toBeUndefined()
    expect(last()).toEqual({ method: 'DELETE', path: '/api/sessions/S1/queue/p3', body: undefined })
    // The queue id is one part of the path.
    answer('DELETE /api/sessions/S%2F1/queue/p%2F3', { status: 204 })
    await cancelQueued('S/1', 'p/3')
    expect(last().path).toBe('/api/sessions/S%2F1/queue/p%2F3')

    // 4xx: the core's code and message.
    answer(
      'POST /api/sessions/S1/commands',
      error(409, 'COMMAND_PENDING', 'A compaction is already queued or running'),
    )
    const refused = await sendCommand('S1', { name: 'compact' }).catch((e: unknown) => e)
    expect(refused).toBeInstanceOf(ApiError)
    expect(refused).toMatchObject({
      status: 409,
      code: 'COMMAND_PENDING',
      message: 'A compaction is already queued or running',
    })
    answer('DELETE /api/sessions/S1/queue/p3', error(404, 'NOT_QUEUED', 'Not queued'))
    const gone = await cancelQueued('S1', 'p3').catch((e: unknown) => e)
    expect(gone).toBeInstanceOf(ApiError)
    expect(gone).toMatchObject({ status: 404, code: 'NOT_QUEUED', message: 'Not queued' })
    answer('GET /api/commands', error(400, 'BAD_REQUEST', 'No list'))
    const noList = await getCommands().catch((e: unknown) => e)
    expect(noList).toBeInstanceOf(ApiError)
    expect(noList).toMatchObject({ status: 400, code: 'BAD_REQUEST', message: 'No list' })
  })
})

describe('calls to another machine (PRD-33)', () => {
  it('request goes to the machine: local as before, another through the core (V1)', async () => {
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
    answer('GET /api/machines/01JX/api/sessions', {
      status: 200,
      body: { sessions: [], seq: 3, run: 'R1' },
    })
    answer('GET /api/machines/a%2Fb/api/sessions', {
      status: 200,
      body: { sessions: [], seq: 0, run: '' },
    })
    await request('GET', '/api/sessions', undefined, TIMEOUT_MS, { machine: 'local' })
    await request('GET', '/api/sessions', undefined, TIMEOUT_MS, { machine: '01JX' })
    await listSessions('a/b')
    expect(calls.map((c) => c.path)).toEqual([
      '/api/sessions',
      '/api/machines/01JX/api/sessions',
      '/api/machines/a%2Fb/api/sessions',
    ])
  })

  it('every forwarded call takes the machine; without it, the local path (V2)', async () => {
    const S = { ...S1, state: 'ended' }
    const view = { items: [], unavailable: false, session: S, pending: [], queued: [] }
    for (const prefix of ['', '/api/machines/a']) {
      answer(`GET ${prefix}/api/sessions`, { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
      answer(`GET ${prefix}/api/sessions/S1/items`, { status: 200, body: { ...view, seq: 1 } })
      answer(`POST ${prefix}/api/sessions`, { status: 200, body: S })
      answer(`POST ${prefix}/api/sessions/S1/prompts`, { status: 200, body: { queueId: 'q1' } })
      answer(`GET ${prefix}/api/dirs?path=%2Fhome`, {
        status: 200,
        body: { path: '/home', parent: '/', dirs: [], roots: ['/'] },
      })
      answer(`POST ${prefix}/api/agents`, { status: 200, body: { id: 'A1' } })
      answer(`GET ${prefix}/api/pictures/P1`, { status: 200, body: {} })
      answer(`GET ${prefix}/api/commands`, { status: 200, body: { commands: [COMPACT] } })
    }
    const run = async (m?: string) => {
      await listSessions(m)
      await getItems('S1', {}, m)
      await createSession('A1', '/w', 'hi', m)
      await sendPrompt('S1', 'hello', m)
      await listDirs('/home', m)
      await addAgent('claude', null, 'work', m)
      await getPicture('P1', m)
      await getCommands({}, m)
    }
    await run()
    const local = calls.splice(0)
    await run('a')
    const remote = calls.splice(0)
    expect(remote.map((c) => c.path)).toEqual(local.map((c) => `/api/machines/a${c.path}`))
    expect(remote.map((c) => c.method)).toEqual(local.map((c) => c.method))
    expect(remote.map((c) => c.body)).toEqual(local.map((c) => c.body))
    expect(local.map((c) => c.path)).toEqual([
      '/api/sessions',
      '/api/sessions/S1/items',
      '/api/sessions',
      '/api/sessions/S1/prompts',
      '/api/dirs?path=%2Fhome',
      '/api/agents',
      '/api/pictures/P1',
      '/api/commands',
    ])
  })

  it('the calls the core does not forward stay local, whatever is passed (V2)', async () => {
    answer('POST /api/auth/login', { status: 204 })
    answer('GET /api/devices', { status: 200, body: { devices: [] } })
    answer('GET /api/push/key', { status: 200, body: { publicKey: 'k' } })
    const extra = (fn: unknown, ...args: unknown[]) =>
      (fn as (...a: unknown[]) => Promise<unknown>)(...args)
    await extra(login, 'pw', 'a')
    await extra(postActivity, 'a')
    await extra(listDevices, 'a')
    await extra(getPushKey, 'a')
    expect(calls.map((c) => c.path)).toEqual([
      '/api/auth/login',
      '/api/activity',
      '/api/devices',
      '/api/push/key',
    ])
  })

  it('listMachines reads the machines and the config hosts (V3)', async () => {
    const box: MachineView = {
      id: '01JX',
      name: 'box',
      target: 'wc@box',
      os: 'linux',
      state: 'connected',
      reason: null,
      actions: [],
      warnings: [{ kind: 'linger', user: 'wc' }],
      compatible: true,
      remoteVersion: '0.8.0',
      remoteApi: 1,
    }
    answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: ['dev'] } })
    expect(await listMachines()).toEqual({ machines: [box], configHosts: ['dev'] })
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual(['GET /api/machines'])
  })

  describe('failures (V3b)', () => {
    afterEach(() => {
      vi.useRealTimers()
    })

    it("another machine's failures are API errors; the app stays reachable", async () => {
      session.phase = 'ready'
      const path = 'GET /api/machines/a/api/sessions'

      answer(path, { status: 500 })
      const noBody = await listSessions('a').catch((e) => e)
      expect(noBody).toBeInstanceOf(ApiError)
      expect(noBody).toMatchObject({
        status: 500,
        code: 'MACHINE_UNREACHABLE',
        message: texts.machineUnreachable,
      })

      answer(path, error(504, 'X', 'm'))
      const withBody = await listSessions('a').catch((e) => e)
      expect(withBody).toBeInstanceOf(ApiError)
      expect(withBody).toMatchObject({ status: 504, code: 'X', message: 'm' })

      answer(path, 'network-error')
      const down = await listSessions('a').catch((e) => e)
      expect(down).toBeInstanceOf(ApiError)
      expect(down).toMatchObject({ status: 0, code: 'MACHINE_UNREACHABLE' })

      vi.useFakeTimers()
      answer(path, 'pending')
      const slow = listSessions('a').catch((e) => e)
      await vi.advanceTimersByTimeAsync(TIMEOUT_MS)
      const timedOut = await slow
      expect(timedOut).toBeInstanceOf(ApiError)
      expect(timedOut).toMatchObject({ status: 0, code: 'MACHINE_UNREACHABLE' })

      expect(session.phase).toBe('ready')
    })

    it("this machine's failures still make the app unreachable", async () => {
      const path = 'GET /api/sessions'
      for (const reply of [{ status: 500 }, error(504, 'X', 'm'), 'network-error' as const]) {
        session.phase = 'ready'
        answer(path, reply)
        await expect(listSessions('local')).rejects.toBeInstanceOf(Unreachable)
        expect(session.phase).toBe('unreachable')
      }

      vi.useFakeTimers()
      session.phase = 'ready'
      answer(path, 'pending')
      const slow = listSessions('local').catch((e) => e)
      await vi.advanceTimersByTimeAsync(TIMEOUT_MS)
      expect(await slow).toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('unreachable')
    })
  })
})

describe('machine management calls (PRD-33)', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('go to the local core with the right paths and bodies', async () => {
    const box = { id: 'a b', name: 'gpu' }
    answer('PATCH /api/machines/a%20b', { status: 200, body: box })
    answer('DELETE /api/machines/a%20b', { status: 204 })
    answer('POST /api/machines/a%20b/connect', { status: 202, body: {} })
    const probe = { probe: 'P', fingerprint: 'SHA256:x', keyType: 'ssh-ed25519' }
    answer('POST /api/machines/a%20b/host-key/probe', { status: 200, body: probe })
    answer('POST /api/machines/a%20b/host-key', { status: 200, body: {} })
    answer('POST /api/machines/a%20b/redeploy', { status: 202, body: { job: 'J' } })

    expect(await renameMachine('a b', 'gpu')).toEqual(box)
    await removeMachine('a b')
    await connectMachine('a b')
    await connectMachine('a b', 'pw')
    expect(await probeHostKey('a b')).toEqual(probe)
    await acceptHostKey('a b', 'P')
    expect(await redeployMachine('a b')).toEqual({ job: 'J' })
    expect(calls.map((c) => `${c.method} ${c.path} ${c.body ?? ''}`.trim())).toEqual([
      'PATCH /api/machines/a%20b {"name":"gpu"}',
      'DELETE /api/machines/a%20b',
      'POST /api/machines/a%20b/connect {}',
      'POST /api/machines/a%20b/connect {"password":"pw"}',
      'POST /api/machines/a%20b/host-key/probe {}',
      'POST /api/machines/a%20b/host-key {"probe":"P"}',
      'POST /api/machines/a%20b/redeploy {}',
    ])
  })

  it('a host key probe waits as long as the core may take', async () => {
    vi.useFakeTimers()
    session.phase = 'ready'
    answer('POST /api/machines/a/host-key/probe', 'pending')
    let settled = false
    probeHostKey('a').then(
      () => (settled = true),
      () => (settled = true),
    )
    await vi.advanceTimersByTimeAsync(SLOW_TIMEOUT_MS - 1)
    expect(settled).toBe(false)
    await vi.advanceTimersByTimeAsync(1)
    expect(settled).toBe(true)
  })

  it("a probe failure with an error body is the core's message, not unreachable", async () => {
    session.phase = 'ready'
    answer(
      'POST /api/machines/a/host-key/probe',
      error(424, 'UNREACHABLE', "Couldn't reach a.lan:22."),
    )
    const e = await probeHostKey('a').catch((x) => x)
    expect(e).toBeInstanceOf(ApiError)
    expect(e).toMatchObject({ code: 'UNREACHABLE', message: "Couldn't reach a.lan:22." })
    expect(session.phase).toBe('ready')
  })
})

describe('adding a machine (PRD-33)', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('probeTarget and addMachine', async () => {
    const found = {
      probe: 'P',
      resolved: { host: 'h', port: 22, user: 'u' },
      keyType: 'ssh-ed25519',
      fingerprint: 'SHA256:x',
      keyWorks: false,
      suggestedName: 'h',
    }
    answer('POST /api/machines/probe', { status: 200, body: found })
    answer('POST /api/machines', { status: 202, body: { job: 'J' } })
    expect(await probeTarget('u@h')).toEqual(found)
    expect(await addMachine('P', 'box')).toEqual({ job: 'J' })
    expect(await addMachine('P', 'box', 'pw')).toEqual({ job: 'J' })
    expect(calls.map((c) => `${c.method} ${c.path} ${c.body}`)).toEqual([
      'POST /api/machines/probe {"target":"u@h"}',
      'POST /api/machines {"probe":"P","name":"box"}',
      'POST /api/machines {"probe":"P","name":"box","password":"pw"}',
    ])
  })

  it('probeTarget waits as long as the core may take', async () => {
    vi.useFakeTimers()
    session.phase = 'ready'
    answer('POST /api/machines/probe', 'pending')
    let settled = false
    probeTarget('h').then(
      () => (settled = true),
      () => (settled = true),
    )
    await vi.advanceTimersByTimeAsync(SLOW_TIMEOUT_MS - 1)
    expect(settled).toBe(false)
    await vi.advanceTimersByTimeAsync(1)
    expect(settled).toBe(true)
  })
})

it('cancelAddJob stops the job (PRD-33)', async () => {
  answer('DELETE /api/machines/jobs/J%201', { status: 204 })
  await cancelAddJob('J 1')
  expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual(['DELETE /api/machines/jobs/J%201'])
})

describe('a sign-in proxy in front of the core', () => {
  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
  })

  it('asks for a 401 instead of a redirect, and does not follow redirects', async () => {
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'r' } })
    const init = vi.mocked(fetch)
    await listSessions()
    const [, sent] = init.mock.calls.at(-1)!
    expect(sent?.redirect).toBe('manual')
    expect(calls.at(-1)!.headers['X-Requested-With']).toBe('XMLHttpRequest')
  })

  for (const [name, reply] of [
    ['a redirect', 'redirect'],
    ['a 401 without an error body', { status: 401 }],
    ['a 403 without an error body', { status: 403 }],
  ] as const) {
    it(`${name} loads the page again, also for a quiet read`, async () => {
      const reload = vi.spyOn(page, 'reload').mockImplementation(() => {})
      session.phase = 'ready'
      session.signedIn = true
      answer('GET /api/auth/state', reply)
      await expect(getAuthState({ quiet: true })).rejects.toBeInstanceOf(Unreachable)
      expect(session.phase).toBe('proxySignIn')
      expect(session.signedIn).toBe(true)
      expect(reload).toHaveBeenCalledTimes(1)
    })
  }

  it('does not load the page again by itself within 30 seconds; Reload does', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    const reload = vi.spyOn(page, 'reload').mockImplementation(() => {})
    answer('GET /api/sessions', 'redirect')
    await expect(listSessions()).rejects.toBeInstanceOf(Unreachable)
    expect(reload).toHaveBeenCalledTimes(1)

    vi.advanceTimersByTime(PROXY_RELOAD_GAP_MS - 1)
    await expect(listSessions()).rejects.toBeInstanceOf(Unreachable)
    expect(reload).toHaveBeenCalledTimes(1)
    expect(session.phase).toBe('proxySignIn')

    reloadForProxy()
    expect(reload).toHaveBeenCalledTimes(2)

    vi.advanceTimersByTime(PROXY_RELOAD_GAP_MS)
    await expect(listSessions()).rejects.toBeInstanceOf(Unreachable)
    expect(reload).toHaveBeenCalledTimes(3)
  })

  it("a 401 with the core's error body still signs out", async () => {
    const reload = vi.spyOn(page, 'reload').mockImplementation(() => {})
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/sessions', error(401, 'UNAUTHORIZED', 'Sign in first.'))
    await expect(listSessions()).rejects.toBeInstanceOf(ApiError)
    expect(session.signedIn).toBe(false)
    expect(session.phase).toBe('ready')
    expect(reload).not.toHaveBeenCalled()
  })
})
