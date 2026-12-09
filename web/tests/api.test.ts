import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  ApiError,
  deleteSession,
  getItems,
  importSession,
  listAgents,
  listExisting,
  listSessions,
  Unreachable,
} from '../src/api'
import { session } from '../src/session'
import { answer, calls, error, useFakeCore } from './harness'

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
  })
})

describe('session calls', () => {
  it('session calls', async () => {
    answer('GET /api/sessions', { status: 200, body: { sessions: [S1] } })
    expect(await listSessions()).toEqual([S1])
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
  })
})
