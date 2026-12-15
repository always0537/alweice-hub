// Updating the Hubs from the browser (PRD-35): what the app keeps of the versions and updates,
// the rules for its buttons, the question before an update, a batch's summary, and the wait while
// this computer's Hub updates.
import { flushPromises } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { startUpdate, type MachineView, type UpdateResult } from '../src/api'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { startSessions } from '../src/sessions'
import { canUpdate, localHasUpdate } from '../src/update'
import { answer, calls, lastSocket, useFakeCore } from './harness'

useFakeCore()

afterEach(() => {
  vi.useRealTimers()
})

async function flush() {
  for (let i = 0; i < 5; i++) await flushPromises()
}

type Listed = MachineView & {
  update: UpdateResult | null
  hasUpdate: boolean
  newerThanLocal: boolean
}

const machine = (id: string, over: Partial<Listed> = {}): Listed => ({
  id,
  name: `box-${id}`,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
  update: null,
  hasUpdate: false,
  newerThanLocal: false,
  ...over,
})

const ok = (body: unknown) => ({ status: 200, body })

/** `GET /api/machines` with the PRD-35 fields: this computer on 0.8.0, 0.9.0 the latest. */
const machineList = (machines: Listed[], over: Record<string, unknown> = {}) =>
  ok({
    machines,
    configHosts: [],
    latest: '0.9.0',
    local: { version: '0.8.0', api: 1, update: null, hasUpdate: false },
    batch: null,
    ...over,
  })

let seq = 0
/** A `machine.*` event from the core. */
async function send(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await flush()
}

/** Signed in with `machines`, the events connected. */
async function signedIn(machines: Listed[], over: Record<string, unknown> = {}) {
  seq = 0
  session.phase = 'ready'
  session.signedIn = true
  answer('GET /api/machines', machineList(machines, over))
  for (const m of machines) {
    answer(`GET /api/machines/${m.id}/api/sessions`, ok({ sessions: [], seq: 0, run: `R-${m.id}` }))
    answer(`GET /api/machines/${m.id}/api/agents`, ok({ agents: [] }))
  }
  await startSessions()
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
  await flush()
}

const machineReads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/machines')

describe('update state (PRD35-S5)', () => {
  it('goes by the core: a newer latest is no update unless it says hasUpdate (V1)', async () => {
    await signedIn([machine('a')])
    expect(machinesState.latest).toBe('0.9.0')
    expect(machinesState.local?.version).toBe('0.8.0')
    expect(localHasUpdate(machinesState)).toBe(false)
    expect(canUpdate(machinesState, machinesState.list[0]!)).toBe(false)
  })

  it('startUpdate posts what to update and answers what the core set out to do (V2)', async () => {
    answer('POST /api/update', { status: 202, body: { local: true, machines: ['a'] } })
    expect(await startUpdate({ local: false, machines: ['a'] })).toEqual({
      local: true,
      machines: ['a'],
    })
    const call = calls.find((c) => c.method === 'POST' && c.path === '/api/update')!
    expect(JSON.parse(call.body!)).toEqual({ local: false, machines: ['a'] })
  })

  it('keeps the versions and updates the machines list and machine.update say (V3)', async () => {
    const batch = { id: 'B1', local: false, machines: ['a'] }
    await signedIn([machine('a', { hasUpdate: true })], { batch })
    expect(machinesState.latest).toBe('0.9.0')
    expect(machinesState.local).toEqual({
      version: '0.8.0',
      api: 1,
      update: null,
      hasUpdate: false,
    })
    expect(machinesState.batch).toEqual(batch)
    expect(machinesState.updates).toEqual({
      a: { update: null, hasUpdate: true, newerThanLocal: false },
    })

    await send('machine.update', { id: 'a', status: 'running' })
    expect(machinesState.updates.a!.update).toEqual({ status: 'running' })
    const failed = {
      status: 'failed',
      step: 'download',
      message: 'Update failed at download: boom\nLog: /tmp/x.log',
      log: null,
      kept: null,
      rollbackFailed: false,
    }
    await send('machine.update', { id: 'local', ...failed })
    expect(machinesState.local?.update).toEqual(failed)
    expect(machinesState.updates.a!.hasUpdate).toBe(true)
  })

  it("leaves another machine's own update events alone", async () => {
    await signedIn([machine('a', { hasUpdate: true })])
    // Relayed from machine a: its own update, which it calls `local`.
    lastSocket().serverSend({
      machine: 'a',
      seq: 5,
      type: 'machine.update',
      session: null,
      data: { id: 'local', status: 'running' },
    })
    await flush()
    expect(machinesState.local?.update).toBeNull()
    expect(machinesState.updates.a!.update).toBeNull()
  })

  it('reads the machines again after events, at most once a second (V15c)', async () => {
    await signedIn([machine('a', { hasUpdate: true }), machine('b')])
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const before = machineReads().length
    const state = { id: 'a', state: 'connected', reason: null, actions: [], warnings: [] }

    for (let i = 0; i < 3; i++) await send('machine.state', state)
    // The state replaces the view, not what is kept of the update.
    expect(machinesState.updates.a!.hasUpdate).toBe(true)
    await vi.advanceTimersByTimeAsync(999)
    expect(machineReads()).toHaveLength(before)
    const batch = { id: 'B2', local: false, machines: ['a'] }
    answer(
      'GET /api/machines',
      machineList(
        [machine('a', { update: { status: 'done', from: '0.8.0', to: '0.9.0' } }), machine('b')],
        { batch, local: { version: '0.8.0', api: 1, update: null, hasUpdate: true } },
      ),
    )
    await vi.advanceTimersByTimeAsync(1)
    await flush()
    expect(machineReads()).toHaveLength(before + 1)
    expect(machinesState.updates.a).toEqual({
      update: { status: 'done', from: '0.8.0', to: '0.9.0' },
      hasUpdate: false,
      newerThanLocal: false,
    })
    expect(machinesState.batch).toEqual(batch)
    expect(machinesState.local?.hasUpdate).toBe(true)

    // A result: read again; a start: not.
    await send('machine.update', { id: 'b', status: 'up_to_date', version: '0.9.0' })
    await vi.advanceTimersByTimeAsync(1000)
    await flush()
    expect(machineReads()).toHaveLength(before + 2)
    await send('machine.update', { id: 'b', status: 'running' })
    await vi.advanceTimersByTimeAsync(1000)
    await flush()
    expect(machineReads()).toHaveLength(before + 2)
    expect(machinesState.updates.b!.update).toEqual({ status: 'running' })
  })
})
