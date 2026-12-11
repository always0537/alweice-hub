import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  openConversation,
  refreshConversation,
  releaseConversation,
  resetConversationCache,
  startConversationCache,
} from '../src/conversations'
import { startEvents } from '../src/events'
import { session } from '../src/session'
import { sessionsState } from '../src/sessions'
import { answer, calls, error, lastSocket, later, sessionOf, useFakeCore } from './harness'

useFakeCore()

/** Lets fetches, events and watchers run (no app is mounted, so no `settle()`). */
async function flush() {
  for (let i = 0; i < 5; i++) await flushPromises()
}
/** What `GET /api/sessions/<id>/items` answers: an ended session unless `state` says otherwise. */
const viewOf = (id: string, over: Record<string, unknown> = {}, state = 'ended') => ({
  items: [],
  unavailable: false,
  session: sessionOf(id, { state: state as never }),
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
const ok = (body: unknown) => ({ status: 200, body })
const ev = (seq: number, type: string, data: unknown = {}, id = 'S1') => ({
  machine: 'local',
  seq,
  type: `session.${type}`,
  session: id,
  data,
})
const text = (seq: number, messageId: string, delta: string, id = 'S1') =>
  ev(seq, 'text', { messageId, delta }, id)
const said = (messageId: string, text: string) => ({ type: 'assistant', text, messageId })
async function send(...events: unknown[]) {
  for (const e of events) lastSocket().serverSend(e)
  await flush()
}
const reads = (id: string) => calls.filter((c) => c.path === `/api/sessions/${id}/items`).length

/** Opens `id` with `view` as its snapshot and waits until it is read. */
async function ready(id = 'S1', over: Record<string, unknown> = {}) {
  answer(`GET /api/sessions/${id}/items`, ok(viewOf(id, over)))
  const c = openConversation(id)
  await flush()
  expect(c.status).toBe('ready')
  return c
}

beforeEach(async () => {
  resetConversationCache()
  session.phase = 'ready'
  startConversationCache()
  startEvents(0, 'R')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
})
afterEach(() => resetConversationCache())

describe('reading', () => {
  it('open reads once and gives the same entry', async () => {
    sessionsState.sessions = [sessionOf('S1', { state: 'ended' })]
    answer(
      'GET /api/sessions/S1/items',
      ok(
        viewOf('S1', {
          items: [{ type: 'user', text: 'hi' }],
          session: sessionOf('S1', { title: 'Newer' }),
        }),
      ),
    )
    const c = openConversation('S1')
    expect(c).toMatchObject({ id: 'S1', status: 'loading', view: null, ui: null })
    await flush()
    expect(reads('S1')).toBe(1)
    expect(c.status).toBe('ready')
    expect(c.view!.items).toEqual([{ type: 'user', text: 'hi' }])
    // The list takes the snapshot's copy of the session.
    expect(sessionsState.sessions![0]!.title).toBe('Newer')

    expect(openConversation('S1')).toBe(c)
    await flush()
    expect(reads('S1')).toBe(1)
  })

  it('events apply to entries, once', async () => {
    const c = await ready()
    await send(text(6, 'm1', 'hi'))
    expect(c.view!.items.at(-1)).toEqual(said('m1', 'hi'))
    expect(c.view!.seq).toBe(6)
    await send(text(6, 'm1', 'hi'))
    expect(c.view!.items).toEqual([said('m1', 'hi')])

    // A session without an entry gets none, and is not read.
    await send(text(7, 'm2', 'x', 'S9'))
    expect(reads('S9')).toBe(0)
  })

  it('events that come while it is read wait for the snapshot', async () => {
    const held = later()
    answer('GET /api/sessions/S1/items', held.reply)
    const c = openConversation('S1')
    await flush()
    await send(text(4, 'm4', 'a'), text(6, 'm6', 'b'), text(7, 'm7', 'c'))
    expect(c.view).toBeNull()
    held.give(ok(viewOf('S1', { seq: 5 })))
    await flush()
    expect(c.status).toBe('ready')
    expect(c.view!.items).toEqual([said('m6', 'b'), said('m7', 'c')])
    expect(c.view!.seq).toBe(7)
  })

  it('a refresh keeps what came meanwhile', async () => {
    const c = await ready()
    const held = later()
    answer('GET /api/sessions/S1/items', held.reply)
    let result: boolean | null = null
    void refreshConversation('S1').then((r) => (result = r))
    await flush()
    expect(reads('S1')).toBe(2)
    await send(text(6, 'm1', 'late'))
    // The old content follows the events while the new one is read.
    expect(c.view!.items).toEqual([said('m1', 'late')])
    expect(c.status).toBe('ready')
    held.give(ok(viewOf('S1', { seq: 5 })))
    await flush()
    expect(c.status).toBe('ready')
    expect(c.view).not.toBeNull()
    expect(c.view!.items).toEqual([said('m1', 'late')])
    expect(result).toBe(true)
  })

  it('a refresh that fails keeps the old content', async () => {
    const c = await ready('S1', { items: [{ type: 'user', text: 'old' }] })
    answer('GET /api/sessions/S1/items', 'network-error')
    expect(await refreshConversation('S1')).toBe(false)
    expect(c.status).toBe('ready')
    expect(c.view!.items).toEqual([{ type: 'user', text: 'old' }])
    expect(session.phase).toBe('ready')

    expect(await refreshConversation('S9')).toBe(false)
    expect(reads('S9')).toBe(0)
  })

  it('read-again reads again', async () => {
    sessionsState.sessions = [sessionOf('S1', { state: 'ended' })]
    const c = await ready()
    answer(
      'GET /api/sessions/S1/items',
      ok(viewOf('S1', { items: [{ type: 'user', text: 'after' }], seq: 20 }, 'running')),
    )
    await send(ev(6, 'updated', sessionOf('S1', { state: 'running' })))
    expect(reads('S1')).toBe(2)
    expect(c.view!.items).toEqual([{ type: 'user', text: 'after' }])
  })
})

describe('asked again while reading', () => {
  /** A ready S1 (`seq` 5) whose next two reads answer when the test says. */
  async function twoReads() {
    const c = await ready()
    const first = later()
    const second = later()
    answer('GET /api/sessions/S1/items', first.reply, second.reply)
    const results: boolean[] = []
    void refreshConversation('S1').then((r) => results.push(r))
    await flush()
    await send(text(30, 'm9', 'late'))
    expect(c.view!.items.at(-1)).toEqual(said('m9', 'late'))
    void refreshConversation('S1').then((r) => results.push(r))
    await flush()
    return { c, first, second, results }
  }

  it('asked again while reading: read once more when the snapshot is older', async () => {
    const { c, first, second, results } = await twoReads()
    first.give(ok(viewOf('S1', { seq: 20 })))
    await flush()
    expect(reads('S1')).toBe(3)
    expect(c.view!.items.at(-1)).toEqual(said('m9', 'late'))
    expect(results).toEqual([])
    second.give(ok(viewOf('S1', { seq: 40, items: [{ type: 'user', text: 'newest' }] })))
    await flush()
    expect(c.view!.items).toEqual([{ type: 'user', text: 'newest' }])
    expect(results).toEqual([true, true])
  })

  it('asked again while reading: the snapshot counts when new enough', async () => {
    const { c, first, results } = await twoReads()
    first.give(ok(viewOf('S1', { seq: 40, items: [{ type: 'user', text: 'new' }] })))
    await flush()
    expect(reads('S1')).toBe(2)
    expect(c.view!.items).toEqual([{ type: 'user', text: 'new' }])
    expect(results).toEqual([true, true])
  })
})

describe('failures', () => {
  it('a 404 takes it off the list and the cache', async () => {
    sessionsState.sessions = [sessionOf('S1'), sessionOf('S2')]
    answer('GET /api/sessions/S1/items', error(404, 'NOT_FOUND', 'gone'))
    const c = openConversation('S1')
    await flush()
    expect(sessionsState.sessions!.map((s) => s.id)).toEqual(['S2'])
    answer('GET /api/sessions/S1/items', ok(viewOf('S1')))
    const again = openConversation('S1')
    expect(again).not.toBe(c)
    await flush()
    expect(reads('S1')).toBe(2)
    expect(again.status).toBe('ready')
  })

  it("a shown conversation that cannot be read shows Can't reach", async () => {
    sessionsState.sessions = [sessionOf('S1', { state: 'ended' })]
    answer('GET /api/sessions/S1/items', 'network-error')
    const c = openConversation('S1')
    await flush()
    expect(session.phase).toBe('unreachable')
    expect(c.status).toBe('failed')
    expect(c.view).toBeNull()

    session.phase = 'ready'
    answer('GET /api/sessions/S1/items', ok(viewOf('S1')))
    expect(openConversation('S1')).toBe(c)
    expect(c.status).toBe('loading')
    await flush()
    expect(reads('S1')).toBe(2)
    expect(c.status).toBe('ready')
  })

  it('an unavailable conversation is dropped once released', async () => {
    const c = await ready('S1', { unavailable: true })
    expect(c.view!.unavailable).toBe(true)
    releaseConversation('S1')
    answer('GET /api/sessions/S1/items', ok(viewOf('S1')))
    const again = openConversation('S1')
    expect(again).not.toBe(c)
    await flush()
    expect(reads('S1')).toBe(2)

    // One that can be read stays once released.
    releaseConversation('S1')
    expect(openConversation('S1')).toBe(again)
  })

  it('a removed session leaves the cache', async () => {
    sessionsState.sessions = [sessionOf('S1'), sessionOf('S2'), sessionOf('S3')]
    const c = await ready()
    await send(ev(6, 'removed'))
    answer('GET /api/sessions/S1/items', ok(viewOf('S1')))
    expect(openConversation('S1')).not.toBe(c)
    await flush()
    expect(reads('S1')).toBe(2)

    // Removed while it is read: the answer makes no entry and does not touch the list.
    const held = later()
    answer('GET /api/sessions/S2/items', held.reply)
    const d = openConversation('S2')
    await flush()
    await send(ev(7, 'removed', {}, 'S2'))
    held.give(ok(viewOf('S2', { seq: 9, session: sessionOf('S2', { title: 'Back' }) })))
    await flush()
    expect(d.view).toBeNull()
    expect(sessionsState.sessions!.map((s) => s.id)).toEqual(['S3'])
    answer('GET /api/sessions/S2/items', ok(viewOf('S2')))
    expect(openConversation('S2')).not.toBe(d)
    await flush()
    expect(reads('S2')).toBe(2)
  })
})

describe('reset', () => {
  it('reset forgets everything until started again', async () => {
    const first = later()
    answer(
      'GET /api/sessions/S1/items',
      first.reply,
      ok(viewOf('S1', { items: [{ type: 'user', text: 'new' }] })),
    )
    openConversation('S1')
    await flush()
    resetConversationCache()
    const c = openConversation('S1')
    expect(c.status).toBe('loading')
    await flush()
    expect(c.status).toBe('ready')
    expect(c.view!.items).toEqual([{ type: 'user', text: 'new' }])

    // The answer to the request sent before is dropped.
    first.give(ok(viewOf('S1', { items: [{ type: 'user', text: 'old' }] })))
    await flush()
    expect(c.view!.items).toEqual([{ type: 'user', text: 'new' }])

    // Not started: no events.
    await send(text(6, 'm1', 'x'))
    expect(c.view!.items).toHaveLength(1)
    startConversationCache()
    await send(text(7, 'm2', 'y'))
    expect(c.view!.items).toEqual([{ type: 'user', text: 'new' }, said('m2', 'y')])
  })
})
