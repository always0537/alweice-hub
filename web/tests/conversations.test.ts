import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  markShown,
  openConversation,
  peekConversation,
  refreshConversation,
  releaseConversation,
  resetConversationCache,
  startConversationCache,
} from '../src/conversations'
import { startEvents } from '../src/events'
import { startResume } from '../src/resume'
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

    // Loading ahead stops on reset too, and starts again with the cache.
    resetConversationCache()
    answer('GET /api/sessions/S2/items', ok(viewOf('S2', {}, 'running')))
    sessionsState.sessions = [sessionOf('S2', { state: 'running' })]
    await flush()
    expect(reads('S2')).toBe(0)
    startConversationCache()
    await flush()
    expect(reads('S2')).toBe(1)
  })
})

describe('loading ahead', () => {
  /** Each of `ids` answers when the test says, as a running session. */
  function held(...ids: string[]) {
    const out: Record<string, ReturnType<typeof later>> = {}
    for (const id of ids) {
      out[id] = later()
      answer(`GET /api/sessions/${id}/items`, out[id].reply)
    }
    return out
  }
  const give = (h: ReturnType<typeof later>, id: string) => h.give(ok(viewOf(id, {}, 'running')))
  const sent = () => calls.filter((c) => c.path.endsWith('/items')).map((c) => c.path.split('/')[3])

  it('the list loads every live conversation, two at a time', async () => {
    const h = held('S1', 'S2', 'S3', 'S4')
    answer('GET /api/sessions/S5/items', ok(viewOf('S5')))
    sessionsState.sessions = ['S1', 'S2', 'S3', 'S4']
      .map((id) => sessionOf(id, { state: 'running' }))
      .concat([sessionOf('S5', { state: 'ended' })])
    await flush()
    expect(sent()).toEqual(['S1', 'S2'])
    give(h.S1!, 'S1')
    await flush()
    expect(sent()).toEqual(['S1', 'S2', 'S3'])
    give(h.S2!, 'S2')
    give(h.S3!, 'S3')
    await flush()
    expect(sent()).toEqual(['S1', 'S2', 'S3', 'S4'])
    give(h.S4!, 'S4')
    await flush()
    expect(sent()).toEqual(['S1', 'S2', 'S3', 'S4'])
    for (const id of ['S1', 'S2', 'S3', 'S4']) expect(openConversation(id).status).toBe('ready')
    await flush()
    expect(reads('S5')).toBe(0)
  })

  it('one being resumed waits without a slot, the others are read (PRD-48)', async () => {
    const h = held('S1', 'S2', 'S3', 'S4')
    sessionsState.sessions = ['S1', 'S2', 'S3', 'S4'].map((id) => sessionOf(id))
    const resumed = later()
    answer('POST /api/sessions/S1/resume', resumed.reply)
    const done = startResume('local', 'S1')
    for (const id of ['S2', 'S3', 'S4', 'S1']) openConversation(id)
    await flush()
    expect(sent()).toHaveLength(2)
    for (const id of ['S2', 'S3', 'S4']) {
      h[id]!.give(ok(viewOf(id)))
      await flush()
    }
    expect(sent().sort()).toEqual(['S2', 'S3', 'S4'])
    for (const id of ['S2', 'S3', 'S4']) expect(openConversation(id).status).toBe('ready')

    resumed.give(error(424, 'AGENT_START_FAILED', 'boom'))
    expect(await done).toBe(false)
    await flush()
    expect(reads('S1')).toBe(1)
    h.S1!.give(ok(viewOf('S1')))
    await flush()
    expect(openConversation('S1').status).toBe('ready')
    expect(reads('S1')).toBe(1)
  })

  it('a read out when resuming starts is used; one to send again waits (PRD-48)', async () => {
    const h = held('S1', 'S2')
    sessionsState.sessions = ['S1', 'S2'].map((id) => sessionOf(id))
    const resumed = later()
    answer('POST /api/sessions/S1/resume', resumed.reply)
    answer('POST /api/sessions/S2/resume', 'pending')
    openConversation('S1')
    openConversation('S2')
    await flush()
    const done = startResume('local', 'S1')
    void startResume('local', 'S2')
    h.S2!.give(ok(viewOf('S2')))
    await flush()
    expect(openConversation('S2').status).toBe('ready')

    // What was missed makes the answer on its way too old.
    await send({ machine: 'local', seq: 9, type: 'resync', session: null, data: {} })
    h.S1!.give(ok(viewOf('S1')))
    await flush()
    expect(openConversation('S1').status).toBe('loading')
    expect(reads('S1')).toBe(1)
    answer('GET /api/sessions/S1/items', ok(viewOf('S1')))
    resumed.give(error(424, 'AGENT_START_FAILED', 'boom'))
    await done
    await flush()
    expect(reads('S1')).toBe(2)
    expect(openConversation('S1').status).toBe('ready')
  })

  it('the shown one goes first', async () => {
    const h = held('S1', 'S2', 'S3', 'S4')
    sessionsState.sessions = ['S1', 'S2', 'S3', 'S4'].map((id) =>
      sessionOf(id, { state: 'running' }),
    )
    await flush()
    expect(sent()).toEqual(['S1', 'S2'])
    openConversation('S4')
    give(h.S1!, 'S1')
    await flush()
    expect(sent()).toEqual(['S1', 'S2', 'S4'])
  })

  it('a failed one with a read queued already goes first once shown', async () => {
    const h = held('S1', 'S2', 'S3', 'S4')
    sessionsState.sessions = [sessionOf('S3', { state: 'running' })]
    await flush()
    h.S3!.give({ status: 500 })
    await flush()
    sessionsState.sessions = ['S1', 'S2', 'S3', 'S4'].map((id) =>
      sessionOf(id, { state: 'running' }),
    )
    await flush()
    expect(sent()).toEqual(['S3', 'S1', 'S2'])
    // S3 failed; asked for again in the background, it waits behind S4.
    void refreshConversation('S3')
    expect(openConversation('S3').status).toBe('loading')
    answer('GET /api/sessions/S3/items', ok(viewOf('S3', {}, 'running')))
    give(h.S1!, 'S1')
    await flush()
    expect(sent()).toEqual(['S3', 'S1', 'S2', 'S3', 'S4'])
  })

  it('a session that starts is loaded', async () => {
    sessionsState.sessions = [sessionOf('S2', { state: 'ended' })]
    answer('GET /api/sessions/S1/items', ok(viewOf('S1', {}, 'running')))
    answer('GET /api/sessions/S2/items', ok(viewOf('S2', {}, 'waiting')))
    await send(ev(6, 'added', sessionOf('S1', { state: 'running' })))
    expect(reads('S1')).toBe(1)
    expect(reads('S2')).toBe(0)
    await send(ev(7, 'state', { state: 'waiting', turnRunning: false }, 'S2'))
    expect(reads('S2')).toBe(1)
    expect(openConversation('S1').status).toBe('ready')
    expect(openConversation('S2').status).toBe('ready')
  })

  it('an ended entry that runs again is read again', async () => {
    sessionsState.sessions = [sessionOf('S1', { state: 'ended' })]
    await ready()
    answer('GET /api/sessions/S1/items', ok(viewOf('S1', { seq: 8 }, 'running')))
    await send(ev(7, 'state', { state: 'running', turnRunning: false }, 'S1'))
    expect(reads('S1')).toBe(2)
  })

  it('a read that fails as it becomes shown is tried again loudly', async () => {
    const h = later()
    answer('GET /api/sessions/S1/items', h.reply)
    sessionsState.sessions = [sessionOf('S1', { state: 'running' })]
    await flush()
    expect(reads('S1')).toBe(1)
    const c = openConversation('S1')
    answer('GET /api/sessions/S1/items', 'network-error')
    // A 5xx without a body: the quiet read only throws.
    h.give({ status: 500 })
    await flush()
    expect(reads('S1')).toBe(2)
    expect(session.phase).toBe('unreachable')
    expect(c.status).toBe('failed')
  })

  it('a read in the background that fails only marks the entry', async () => {
    const h = later()
    answer('GET /api/sessions/S1/items', h.reply)
    sessionsState.sessions = [sessionOf('S1', { state: 'running' })]
    await flush()
    h.give({ status: 500 })
    await flush()
    expect(reads('S1')).toBe(1)
    expect(session.phase).toBe('ready')
    answer('GET /api/sessions/S1/items', ok(viewOf('S1', {}, 'running')))
    const c = openConversation('S1')
    expect(c.status).toBe('loading')
    await flush()
    expect(reads('S1')).toBe(2)
    expect(c.status).toBe('ready')
  })
})

describe('resync', () => {
  it('resync reads the live ones again and forgets the ended ones', async () => {
    sessionsState.sessions = [
      sessionOf('S1', { state: 'running' }),
      sessionOf('S2', { state: 'running' }),
      sessionOf('S3', { state: 'ended' }),
      sessionOf('S4', { state: 'ended' }),
    ]
    answer('GET /api/sessions/S1/items', ok(viewOf('S1', { items: [{ type: 'user', text: 'a' }] }, 'running')))
    const s2 = later()
    answer('GET /api/sessions/S2/items', ok(viewOf('S2', {}, 'running')), s2.reply)
    await flush()
    const live = openConversation('S1')
    releaseConversation('S1')
    expect(live.status).toBe('ready')
    const reading = openConversation('S2')
    releaseConversation('S2')
    expect(reading.status).toBe('ready')
    const ended = await ready('S3')
    releaseConversation('S3')
    const shown = await ready('S4')
    // S2 is being read again when the resync comes.
    void refreshConversation('S2')
    await flush()
    expect(reads('S2')).toBe(2)

    const r1 = later()
    answer('GET /api/sessions/S1/items', r1.reply)
    answer('GET /api/sessions/S2/items', ok(viewOf('S2', { seq: 50, items: [{ type: 'user', text: 'fresh' }] }, 'running')))
    answer('GET /api/sessions/S4/items', ok(viewOf('S4', { seq: 50, items: [{ type: 'user', text: 'again' }] })))
    await send({ machine: 'local', seq: 40, type: 'resync', session: null, data: {} })
    expect(reads('S1')).toBe(2)
    // Read again in the background: the old content stays meanwhile.
    expect(live.view!.items).toEqual([{ type: 'user', text: 'a' }])
    expect(live.status).toBe('ready')
    r1.give(ok(viewOf('S1', { seq: 50, items: [{ type: 'user', text: 'b' }] }, 'running')))
    await flush()
    expect(live.view!.items).toEqual([{ type: 'user', text: 'b' }])

    // The answer to the read that was out is thrown away, and S2 is read once more.
    s2.give(ok(viewOf('S2', { seq: 3, items: [{ type: 'user', text: 'stale' }] }, 'running')))
    await flush()
    expect(reads('S2')).toBe(3)
    expect(reading.view!.items).toEqual([{ type: 'user', text: 'fresh' }])

    // The shown ended one is read again and kept; the other ended one is forgotten.
    expect(reads('S4')).toBe(2)
    expect(openConversation('S4')).toBe(shown)
    expect(shown.view!.items).toEqual([{ type: 'user', text: 'again' }])
    answer('GET /api/sessions/S3/items', ok(viewOf('S3')))
    expect(openConversation('S3')).not.toBe(ended)
  })
})

describe('keeping ended ones', () => {
  const ids = Array.from({ length: 21 }, (_, i) => `S${String(i + 1).padStart(2, '0')}`)

  /** Opens, shows and leaves each of `list`, in order. */
  async function showEach(list: string[]) {
    for (const id of list) {
      await ready(id)
      markShown(id)
      releaseConversation(id)
    }
  }

  it('twenty ended conversations stay, the least recently shown goes', async () => {
    await showEach(ids)
    // The other 20 stay.
    for (const id of ids.slice(1)) expect(openConversation(id).status).toBe('ready')
    const s01 = openConversation('S01')
    expect(s01.status).toBe('loading')
  })

  it('one never shown goes first', async () => {
    answer('GET /api/sessions/S00/items', ok(viewOf('S00')))
    openConversation('S00')
    await flush()
    releaseConversation('S00')
    await showEach(ids.slice(0, 20))
    // S00 was never shown: it went, and S01 stays.
    expect(openConversation('S01').status).toBe('ready')
    expect(openConversation('S00').status).toBe('loading')
  })

  it('the one shown now is never dropped, and live ones do not count', async () => {
    sessionsState.sessions = [sessionOf('L1', { state: 'running' })]
    answer('GET /api/sessions/L1/items', ok(viewOf('L1', {}, 'running')))
    await flush()
    const first = await ready('S01')
    markShown('S01')
    // S01 stays shown while 20 more are shown and left.
    await showEach(ids.slice(1))
    expect(openConversation('S01')).toBe(first)
    // S02 went instead, and the live L1 does not count.
    expect(openConversation('S02').status).toBe('loading')
    expect(openConversation('L1').status).toBe('ready')
  })

  it('an entry that ends is kept as it is and counts as ended', async () => {
    sessionsState.sessions = [sessionOf('L1', { state: 'running' })]
    answer(
      'GET /api/sessions/L1/items',
      ok(viewOf('L1', { items: [{ type: 'user', text: 'kept' }] }, 'running')),
    )
    await flush()
    await send(ev(6, 'updated', sessionOf('L1', { state: 'ended' }), 'L1'))
    expect(reads('L1')).toBe(1)
    const l1 = openConversation('L1')
    expect(l1.view!.items).toEqual([{ type: 'user', text: 'kept' }])
    expect(l1.view!.pending).toEqual([])
    markShown('L1')
    releaseConversation('L1')
    // Now ended and shown before the 20 others: it goes first.
    await showEach(ids.slice(0, 20))
    expect(openConversation('S01').status).toBe('ready')
    expect(openConversation('L1').status).toBe('loading')
  })
})

describe('other machines (PRD-33)', () => {
  it("an id on two machines: each event goes to its own machine's entry (V17)", async () => {
    const mine = await ready()
    answer('GET /api/machines/a/api/sessions/S1/items', ok(viewOf('S1')))
    const theirs = openConversation('S1', 'a')
    await flush()
    expect(theirs).not.toBe(mine)
    expect(theirs).toMatchObject({ machine: 'a', id: 'S1', status: 'ready' })
    expect(calls.filter((c) => c.path === '/api/machines/a/api/sessions/S1/items')).toHaveLength(1)

    // Their seq counts on its own: 6 is new to a, whatever this machine has seen.
    await send({ ...text(6, 'm1', 'there'), machine: 'a' })
    expect(theirs.view!.items).toEqual([said('m1', 'there')])
    expect(mine.view!.items).toEqual([])

    await send(text(6, 'm2', 'here'))
    expect(mine.view!.items).toEqual([said('m2', 'here')])
    expect(theirs.view!.items).toEqual([said('m1', 'there')])

    // Removed on a: only a's entry goes.
    await send({ ...ev(7, 'removed', {}), machine: 'a' })
    expect(peekConversation('S1', 'a')).toBeNull()
    expect(peekConversation('S1')).toBe(mine)
  })
})
