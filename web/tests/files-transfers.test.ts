// The transfers between machines (PRD-39 I14): the one list, read once and kept up by
// `transfers.changed` events, read again after missed events or once usable again, and the
// calls that act on a transfer (V1, V2).
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { startEvents, stopEvents } from '../src/events'
import {
  cancelTransfer,
  clearFinished,
  reloadTransfers,
  results,
  type Transfer,
  transfers,
  transfersStatus,
  unfinishedCount,
  unfinishedOn,
} from '../src/files/transfers'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { answer, calls, error, lastSocket, later, useFakeCore } from './harness'

useFakeCore()

const transfer = (id: string, over: Partial<Transfer> = {}): Transfer => ({
  id,
  op: 'copy',
  from: 'm1',
  to: 'local',
  dest: '/in',
  name: 'data',
  count: 1,
  state: 'running',
  wait: null,
  files: 2,
  doneFiles: 0,
  bytes: 10,
  doneBytes: 0,
  speed: null,
  eta: null,
  failed: 0,
  at: 1,
  ended: null,
  ...over,
})

const listed = (...list: Transfer[]) => ({ status: 200, body: { transfers: list } })
const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/transfers').length
const ids = () => transfers().value.map((t) => t.id)

let seq = 0
function send(data: unknown) {
  lastSocket().serverSend({
    machine: 'local',
    seq: ++seq,
    type: 'transfers.changed',
    session: null,
    data,
  })
}

beforeEach(() => {
  seq = 0
  session.phase = 'ready'
  session.signedIn = true
  startEvents(0, 'R0')
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R0' },
  })
})

afterEach(() => {
  stopEvents()
})

describe('the list (V1)', () => {
  it('reads once, then follows the events: new ones first, the same id in place', async () => {
    answer('GET /api/transfers', listed(transfer('T2'), transfer('T1')))
    const list = transfers()
    expect(transfers()).toBe(list)
    expect(transfersStatus().value).toBe('loading')
    await flushPromises()
    expect(reads()).toBe(1)
    expect(transfersStatus().value).toBe('ready')
    expect(ids()).toEqual(['T2', 'T1'])

    send({ transfer: transfer('T3') })
    send({ transfer: transfer('T1', { doneFiles: 1 }) })
    expect(list.value.map((t) => [t.id, t.doneFiles])).toEqual([
      ['T3', 0],
      ['T2', 0],
      ['T1', 1],
    ])
    send({ cleared: ['T1'] })
    expect(ids()).toEqual(['T3', 'T2'])
    expect(reads()).toBe(1)
  })

  it('leaves out events of other machines and of other kinds', async () => {
    answer('GET /api/transfers', listed())
    transfers()
    await flushPromises()
    lastSocket().serverSend({
      machine: 'm1',
      seq: 1,
      type: 'transfers.changed',
      session: null,
      data: { transfer: transfer('T9') },
    })
    send({ job: { id: 'J1' } })
    expect(ids()).toEqual([])
  })

  it('keeps what events said while the list was being read', async () => {
    const reply = later()
    answer('GET /api/transfers', reply.reply)
    transfers()
    await flushPromises()
    send({ transfer: transfer('T1', { doneFiles: 2 }) })
    send({ transfer: transfer('T4') })
    send({ cleared: ['T0'] })
    reply.give(listed(transfer('T1'), transfer('T0')))
    await flushPromises()
    expect(transfers().value.map((t) => [t.id, t.doneFiles])).toEqual([
      ['T4', 0],
      ['T1', 2],
    ])
  })

  it('says a read failed, and reads again when asked', async () => {
    answer('GET /api/transfers', error(500, 'INTERNAL', 'broken'), listed(transfer('T1')))
    transfers()
    await flushPromises()
    expect(transfersStatus().value).toBe('error')
    // The page itself stays as it is.
    expect(session.signedIn).toBe(true)
    const again = reloadTransfers()
    expect(transfersStatus().value).toBe('loading')
    await again
    expect(transfersStatus().value).toBe('ready')
    expect(ids()).toEqual(['T1'])
  })

  it('reads again after a resync', async () => {
    answer('GET /api/transfers', listed(), listed(transfer('T1')))
    transfers()
    await flushPromises()
    lastSocket().serverSend({ machine: 'local', seq: 7, type: 'resync', session: null, data: {} })
    await flushPromises()
    expect(reads()).toBe(2)
    expect(ids()).toEqual(['T1'])
  })

  it('empties while locked and reads again once unlocked', async () => {
    answer('GET /api/transfers', listed(transfer('T1')), listed(transfer('T2')))
    transfers()
    await flushPromises()
    lockState.locked = true
    await flushPromises()
    expect(ids()).toEqual([])
    expect(transfersStatus().value).toBe('loading')
    lockState.locked = false
    await flushPromises()
    expect(reads()).toBe(2)
    expect(ids()).toEqual(['T2'])
  })

  it('counts only the transfers not finished', async () => {
    answer(
      'GET /api/transfers',
      listed(
        ...(['queued', 'running', 'waiting', 'done', 'partial', 'failed', 'cancelled'] as const).map(
          (state, i) => transfer(`T${i}`, { state }),
        ),
      ),
    )
    const count = unfinishedCount()
    await flushPromises()
    expect(count.value).toBe(3)
    send({ transfer: transfer('T1', { state: 'done' }) })
    expect(count.value).toBe(2)
  })
})

describe('acting on transfers (V2)', () => {
  it('cancels one: its answer takes its place', async () => {
    answer('GET /api/transfers', listed(transfer('T2'), transfer('T1')))
    transfers()
    await flushPromises()
    answer('POST /api/transfers/T1/cancel', {
      status: 200,
      body: { transfer: transfer('T1', { state: 'cancelled' }) },
    })
    await cancelTransfer('T1')
    expect(calls.filter((c) => c.path === '/api/transfers/T1/cancel')).toHaveLength(1)
    expect(transfers().value.map((t) => [t.id, t.state])).toEqual([
      ['T2', 'running'],
      ['T1', 'cancelled'],
    ])
  })

  it('clears the finished ones by what the core cleared', async () => {
    answer(
      'GET /api/transfers',
      listed(transfer('T2'), transfer('T1', { state: 'done' }), transfer('T0', { state: 'failed' })),
    )
    transfers()
    await flushPromises()
    answer('POST /api/transfers/clear', { status: 200, body: { cleared: ['T1', 'T0'] } })
    await clearFinished()
    expect(calls.filter((c) => c.method === 'POST' && c.path === '/api/transfers/clear')).toHaveLength(1)
    expect(ids()).toEqual(['T2'])
  })

  it("gives a transfer's results", async () => {
    const items = [
      { rel: 'a/train.log', error: { code: 'CHANGED', message: 'changed while copying' } },
      { rel: 'data/a:b.png', savedAs: 'data/a_b.png' },
    ]
    answer('GET /api/transfers/T1/results', { status: 200, body: { items } })
    expect(await results('T1')).toEqual(items)
  })

  it('counts the unfinished ones through a machine', async () => {
    answer(
      'GET /api/transfers',
      listed(
        transfer('T1', { from: 'm1', to: 'local' }),
        transfer('T2', { from: 'local', to: 'm1', state: 'queued' }),
        transfer('T3', { from: 'm2', to: 'local', state: 'waiting' }),
        transfer('T4', { from: 'm1', to: 'm2', state: 'done' }),
      ),
    )
    transfers()
    await flushPromises()
    expect(unfinishedOn('m1')).toBe(2)
    expect(unfinishedOn('m2')).toBe(1)
    expect(unfinishedOn('local')).toBe(3)
  })
})
