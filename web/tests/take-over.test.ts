// Whose a running conversation is (PRD-57): this Hub's own, or one another Hub started, which can
// be read here and taken over, but not talked to.
import { flushPromises } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import { session } from '../src/session'
import { isOwn, resetSessions, sessionsOf, sessionsState, startSessions } from '../src/sessions'
import { answer, calls, error, lastSocket, sessionOf, useFakeCore, type Reply } from './harness'

useFakeCore()

const MINE = 'a'.repeat(64)
const THEIRS = 'b'.repeat(64)

const ok = (body: unknown) => ({ status: 200, body })
const LAUNCHES = 'GET /api/launches'
const launches = (...owners: string[]) => ok({ owners })
const reads = () => calls.filter((c) => c.path === '/api/launches').length

const BOX: MachineView = {
  id: 'm1',
  name: 'box',
  target: 'wc@box',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 2,
}

const running = (id: string, owner: string) => sessionOf(id, { state: 'running', owner })

/** An event of no session, as `machine` sends it. */
const launchesChanged = (seq: number, machine = 'local') => ({
  machine,
  seq,
  type: 'launches.changed',
  session: null,
  data: {},
})

function hello() {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: { m1: 'R1' } },
  })
}

describe('whose a conversation is', () => {
  /** Signed in, with a conversation on `m1` for each of the `owners` given. */
  async function signedIn(owned: Reply, ...owners: string[]) {
    session.phase = 'ready'
    session.signedIn = true
    answer(LAUNCHES, owned)
    answer('GET /api/machines', ok({ machines: [BOX], configHosts: [] }))
    const sessions = owners.map((owner, i) => running(`R${i}`, owner))
    answer('GET /api/machines/m1/api/sessions', ok({ sessions, seq: 0, run: 'R1' }))
    answer('GET /api/machines/m1/api/agents', ok({ agents: [] }))
    await startSessions()
    hello()
    await flushPromises()
  }
  const remote = () =>
    [...sessionsOf('m1').sessions!].reverse().map((s) => isOwn(s, 'm1'))

  it('on this machine, by what its owner says (V1)', () => {
    expect(isOwn(running('S1', 'self'), 'local')).toBe(true)
    expect(isOwn(running('S1', THEIRS), 'local')).toBe(false)
  })

  it('on another machine, by the owners the core lists (V2)', async () => {
    await signedIn(launches(MINE), MINE, THEIRS, 'self')
    expect(remote()).toEqual([true, false, false])
  })

  it('is not known on another machine until the owners are read', async () => {
    await signedIn('pending', MINE)
    expect(remote()).toEqual([null])
  })

  it("follows this Hub's launches.changed only (V3)", async () => {
    await signedIn(launches(), MINE)
    expect(remote()).toEqual([false])
    const before = reads()

    answer(LAUNCHES, launches(MINE))
    lastSocket().serverSend(launchesChanged(1, 'm1'))
    await flushPromises()
    expect(reads()).toBe(before)

    lastSocket().serverSend(launchesChanged(1))
    await flushPromises()
    expect(reads()).toBe(before + 1)
    expect(remote()).toEqual([true])
  })

  it('is read again after a resync, and forgotten on signing out (V4)', async () => {
    await signedIn(launches(), MINE)
    answer(LAUNCHES, launches(MINE))
    lastSocket().serverSend({ machine: 'local', seq: 9, type: 'resync', session: null, data: {} })
    await flushPromises()
    expect(remote()).toEqual([true])

    resetSessions()
    await signedIn('pending', MINE)
    expect(remote()).toEqual([null])
  })

  it('leaves the lists alone when it cannot be read, and is read on the next event (V13)', async () => {
    await signedIn(error(500, 'INTERNAL', 'no'), MINE)
    expect(session.phase).toBe('ready')
    expect(remote()).toEqual([null])

    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'session.added',
      session: 'S1',
      data: running('S1', 'self'),
    })
    expect(sessionsState.sessions?.map((s) => s.id)).toEqual(['S1'])

    answer(LAUNCHES, launches(MINE))
    lastSocket().serverSend(launchesChanged(2))
    await flushPromises()
    expect(remote()).toEqual([true])

    answer(LAUNCHES, error(500, 'INTERNAL', 'no'))
    lastSocket().serverSend(launchesChanged(3))
    await flushPromises()
    expect(remote()).toEqual([true])
  })
})
