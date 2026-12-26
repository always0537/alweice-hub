// The other machines (PRD-33): their list, each one's sessions and cursor, and what the
// `machine.*` events change.
import { flushPromises } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { effectScope, nextTick } from 'vue'
import type { MachineView } from '../src/api'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import {
  reloadSessions,
  resetSessions,
  sessionsOf,
  sessionsState,
  startSessions,
  watchSignIn,
} from '../src/sessions'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  sessionOf,
  sockets,
  useFakeCore,
} from './harness'

useFakeCore()

async function flush() {
  for (let i = 0; i < 5; i++) await flushPromises()
}

const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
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
  ...over,
})
const ok = (body: unknown) => ({ status: 200, body })
const list = (sessions: unknown[], seq: number, run: string, over: object = {}) =>
  ok({ sessions, seq, run, ...over })
const local = (seq: number, type: string, data: unknown, id = 'S1') => ({
  machine: 'local',
  seq,
  type,
  session: id,
  data,
})
const machineEvent = (seq: number, type: string, data: unknown) => ({
  machine: 'local',
  seq,
  type,
  session: null,
  data,
})
const query = (s: { url: string }) => [...new URL(s.url).searchParams].map(([k, v]) => `${k}=${v}`)
const paths = () => calls.map((c) => `${c.method} ${c.path}`)

type Answer = ReturnType<typeof ok>

/**
 * Signs in with machines `a` and `b` (or those given), each with an empty list unless `lists`
 * says otherwise, and connects the events.
 */
async function signedIn(
  machines = [machine('a'), machine('b')],
  lists: Record<string, Answer> = {},
) {
  session.phase = 'ready'
  session.signedIn = true
  answer('GET /api/sessions', list([sessionOf('L1')], 3, 'R0'))
  answer('GET /api/quotas', ok({ seq: 3, quotas: [] }))
  answer('GET /api/machines', ok({ machines, configHosts: [] }))
  for (const m of machines) {
    answer(`GET /api/machines/${m.id}/api/sessions`, lists[m.id] ?? list([], 0, `R-${m.id}`))
    // As the core forwards it: a machine offline or incompatible gets no answer of its own.
    answer(
      `GET /api/machines/${m.id}/api/agents`,
      m.state === 'offline'
        ? error(503, 'MACHINE_OFFLINE', 'offline')
        : !m.compatible
          ? error(409, 'MACHINE_INCOMPATIBLE', 'incompatible')
          : ok({ agents: [] }),
    )
  }
  await startSessions()
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R0', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
}
const answerList = (m: string, reply: Answer) =>
  answer(`GET /api/machines/${m}/api/sessions`, reply)

describe('machines (PRD-33)', () => {
  it('signing in reads the machines, local first (V8)', async () => {
    await signedIn()
    expect(paths()).toContain('GET /api/machines')
    expect(machinesState.order).toEqual(['local', 'a', 'b'])
    expect(machinesState.list).toEqual([machine('a'), machine('b')])
    expect(sessionsState.sessions?.map((s) => s.id)).toEqual(['L1'])
  })

  it('machine.* events change the machine they name (V9)', async () => {
    await signedIn()
    const socket = lastSocket()

    socket.serverSend(
      machineEvent(4, 'machine.state', {
        id: 'a',
        state: 'offline',
        reason: 'unreachable',
        actions: ['reconnect'],
        warnings: [],
        compatible: true,
        remoteVersion: '0.8.0',
        remoteApi: 1,
      }),
    )
    expect(machinesState.list[0]).toMatchObject({
      id: 'a',
      state: 'offline',
      reason: 'unreachable',
      actions: ['reconnect'],
    })
    // Not the local machine, and not b.
    expect(machinesState.list[1]).toEqual(machine('b'))

    socket.serverSend(machineEvent(5, 'machine.renamed', { id: 'a', name: 'lab' }))
    expect(machinesState.list[0].name).toBe('lab')

    // Added: the machines are read again, and the new one's list; connected and compatible, its
    // quotas too (PRD-34).
    const all = [machine('a'), machine('b'), machine('c')]
    answer('GET /api/machines', ok({ machines: all, configHosts: [] }))
    answer('GET /api/machines/c/api/sessions', list([sessionOf('C1')], 2, 'R-c'))
    answer('GET /api/machines/c/api/agents', ok({ agents: [] }))
    calls.length = 0
    socket.serverSend(machineEvent(6, 'machine.added', { id: 'c', name: 'box-c' }))
    await flush()
    // a, offline above, is listed connected again: its quotas are read too.
    expect(paths()).toEqual([
      'GET /api/machines',
      'GET /api/machines/a/api/quotas',
      'GET /api/machines/c/api/quotas',
      'GET /api/machines/c/api/sessions',
      'GET /api/machines/c/api/agents',
    ])
    expect(machinesState.order).toEqual(['local', 'a', 'b', 'c'])
    expect(sessionsOf('c').sessions?.map((s) => s.id)).toEqual(['C1'])

    socket.serverSend(machineEvent(7, 'machine.removed', { id: 'c', name: 'box-c' }))
    expect(machinesState.order).toEqual(['local', 'a', 'b'])
    expect(machinesState.list.map((x) => x.id)).toEqual(['a', 'b'])
    expect(sessionsOf('c').sessions).toBeNull()

    // A job adding a machine: its latest step.
    socket.serverSend(
      machineEvent(8, 'machine.add', { job: 'J1', step: 'connect', status: 'running' }),
    )
    socket.serverSend(machineEvent(9, 'machine.add', { job: 'J1', status: 'done', machine: 'c' }))
    expect(machinesState.jobs).toEqual({ J1: { status: 'done', machine: 'c' } })

    // The local list is not touched by any of it.
    expect(sessionsState.sessions?.map((s) => s.id)).toEqual(['L1'])
  })

  it("each machine keeps its own list, moved only by its own events (V10, V11)", async () => {
    await signedIn(undefined, { a: list([sessionOf('S1')], 7, 'R1') })
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S1'])
    // The first connection starts a from its list.
    expect(query(sockets[0])).toEqual(['since=3', 'run=R0', 'm=a:R1:7', 'm=b:R-b:0'])

    const socket = lastSocket()
    socket.serverSend({ ...local(8, 'session.added', sessionOf('S2'), 'S2'), machine: 'a' })
    // No newer than a's list: already in it.
    socket.serverSend({ ...local(6, 'session.added', sessionOf('S0'), 'S0'), machine: 'a' })
    // A local event with a larger seq is not a's.
    socket.serverSend(local(20, 'session.added', sessionOf('S9'), 'S9'))
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S2', 'S1'])
    expect(sessionsState.sessions?.map((s) => s.id)).toEqual(['S9', 'L1'])
    // A local event with a's session id leaves a's alone.
    socket.serverSend(local(21, 'session.removed', {}, 'S1'))
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S2', 'S1'])
  })

  it('an offline or incompatible machine shows the list kept (V12)', async () => {
    await signedIn([machine('a', { state: 'offline' }), machine('b', { compatible: false })], {
      a: list([sessionOf('S1')], 0, '', { offline: true }),
      b: list([sessionOf('S2')], 0, '', { incompatible: true }),
    })
    expect(sessionsOf('a')).toMatchObject({ offline: true, incompatible: false, agents: null })
    expect(sessionsOf('b')).toMatchObject({ offline: false, incompatible: true, agents: null })
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S1'])
    expect(sessionsOf('b').sessions?.map((s) => s.id)).toEqual(['S2'])
    expect(query(sockets[0])).toEqual(['since=3', 'run=R0', 'm=a::0', 'm=b::0'])
  })

  it("machine.resync reads that machine's list, agents and quotas again, only (V13)", async () => {
    await signedIn()
    calls.length = 0
    answerList('a', list([sessionOf('S5')], 2, 'R-a2'))
    lastSocket().serverSend(machineEvent(4, 'machine.resync', { id: 'a' }))
    await flush()
    expect(paths().sort()).toEqual(
      [
        'GET /api/machines/a/api/agents',
        'GET /api/machines/a/api/quotas',
        'GET /api/machines/a/api/sessions',
      ].sort(),
    )
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S5'])
  })

  it('back online: no longer offline; the resync then reads the list (V14)', async () => {
    await signedIn([machine('a', { state: 'offline' })], {
      a: list([sessionOf('S1')], 0, '', { offline: true }),
    })
    expect(sessionsOf('a').offline).toBe(true)
    lastSocket().serverSend(machineEvent(4, 'machine.state', { id: 'a', state: 'connected' }))
    expect(sessionsOf('a').offline).toBe(false)
    expect(machinesState.list[0].state).toBe('connected')
    answerList('a', list([sessionOf('S1'), sessionOf('S2')], 9, 'R1'))
    lastSocket().serverSend(machineEvent(5, 'machine.resync', { id: 'a' }))
    await flush()
    expect(sessionsOf('a')).toMatchObject({ offline: false })
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S2', 'S1'])
    // An offline machine whose state says so is offline again.
    lastSocket().serverSend(machineEvent(6, 'machine.state', { id: 'a', state: 'offline' }))
    expect(sessionsOf('a').offline).toBe(true)
  })

  it("sessionsState is this machine's list (V15)", async () => {
    await signedIn()
    expect(sessionsOf('local')).toBe(sessionsState)
    resetSessions()
    expect(sessionsOf('local')).toBe(sessionsState)
    expect(sessionsState.sessions).toBeNull()
    expect(machinesState.order).toEqual(['local'])
    expect(sessionsOf('a').sessions).toBeNull()
  })
})

describe('what a notification waits on (PRD-34)', () => {
  it('the machines are loaded once read, not when the read fails, and not after signing out', async () => {
    const machines = later()
    answer('GET /api/machines', machines.reply)
    answer('GET /api/machines/a/api/sessions', list([], 0, 'R-a'))
    answer('GET /api/machines/a/api/agents', ok({ agents: [] }))
    const scope = effectScope()
    scope.run(() => watchSignIn())
    try {
      session.phase = 'ready'
      session.signedIn = true
      await nextTick()
      await flush()
      expect(paths()).toContain('GET /api/machines')
      expect(machinesState.loaded).toBe(false)
      machines.give(ok({ machines: [machine('a')], configHosts: [] }))
      await flush()
      expect(machinesState.loaded).toBe(true)

      session.signedIn = false
      await nextTick()
      await flush()
      expect(machinesState.loaded).toBe(false)

      answer('GET /api/machines', error(500, 'INTERNAL', 'broken'))
      session.signedIn = true
      await nextTick()
      await flush()
      expect(calls.filter((c) => c.path === '/api/machines')).toHaveLength(2)
      expect(machinesState.loaded).toBe(false)
    } finally {
      scope.stop()
    }
  })

  it("reading one machine's list again reads only that machine's", async () => {
    await signedIn(undefined, { a: list([sessionOf('S1')], 7, 'R1') })
    calls.length = 0
    answerList('a', list([sessionOf('S2'), sessionOf('S1')], 8, 'R1'))
    await reloadSessions('a')
    // Its agents come along (as on machine.resync), and which sessions are this Hub's; no other
    // machine's list, nor this one's.
    expect(paths().sort()).toEqual([
      'GET /api/launches',
      'GET /api/machines/a/api/agents',
      'GET /api/machines/a/api/sessions',
    ])
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S2', 'S1'])

    // Failing, the list stays as it was.
    answerList('a', error(503, 'MACHINE_OFFLINE', 'offline') as Answer)
    await reloadSessions('a')
    expect(sessionsOf('a').sessions?.map((s) => s.id)).toEqual(['S2', 'S1'])

    // This machine's: read as when signing in.
    calls.length = 0
    answer('GET /api/sessions', list([sessionOf('L2'), sessionOf('L1')], 4, 'R0'))
    await reloadSessions('local')
    expect(paths()).toContain('GET /api/sessions')
    expect(sessionsState.sessions?.map((s) => s.id)).toEqual(['L2', 'L1'])
  })
})

describe("this machine's OS (PRD-37)", () => {
  it('is read with the machines, and forgotten on signing out', async () => {
    answer(
      'GET /api/hub',
      ok({ api: 1, version: '0.8.0', pid: 1, os: 'windows', features: ['files'] }),
    )
    await startSessions()
    await flush()
    expect(machinesState.localOs).toBe('windows')
    resetSessions()
    expect(machinesState.localOs).toBeNull()
  })

  it('is null from a core too old to say', async () => {
    await startSessions()
    await flush()
    expect(machinesState.localVersion).toBe('0.8.0')
    expect(machinesState.localOs).toBeNull()
  })
})
