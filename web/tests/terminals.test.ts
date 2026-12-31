import { flushPromises } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { effectScope, nextTick } from 'vue'
import type { MachineView } from '../src/api'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { startSessions, watchSignIn } from '../src/sessions'
import {
  endTerminal,
  isOwnTerminal,
  replaceLaunched,
  startTerminal,
  terminalsOf,
} from '../src/terminals'
import {
  answer,
  aTerminal,
  calls,
  error,
  lastSocket,
  later,
  useFakeCore,
} from './harness'

useFakeCore()

const LOCAL = 'GET /api/terminals'
const REMOTE = 'GET /api/machines/a/api/terminals'

const ok = (body: unknown) => ({ status: 200, body })
const listOf = (...ids: string[]) => ok({ terminals: ids.map((id) => aTerminal(id)) })
const idsOf = (m: string) => terminalsOf(m).terminals?.map((t) => t.id)
const asked = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key).length

const machine = (over: Partial<MachineView> = {}): MachineView => ({
  id: 'a',
  name: 'box',
  target: 'wc@a',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.21.0',
  remoteApi: 1,
  features: ['terminals'],
  ...over,
})

function send(type: string, data: unknown, from = 'local') {
  lastSocket().serverSend({ machine: from, seq: 100, type, session: null, data })
}

async function flush() {
  for (let i = 0; i < 5; i++) await flushPromises()
}

async function signedIn(machines: MachineView[] = []) {
  session.phase = 'ready'
  session.signedIn = true
  answer('GET /api/machines', ok({ machines, configHosts: [] }))
  answer('GET /api/machines/a/api/sessions', ok({ sessions: [], seq: 0, run: 'A' }))
  answer('GET /api/machines/a/api/agents', ok({ agents: [] }))
  answer('GET /api/machines/a/api/quotas', ok({ seq: 0, quotas: [] }))
  await startSessions()
  await flush()
}

describe('the lists of terminals', () => {
  it('are read at sign-in and follow the events of their own machine', async () => {
    answer(LOCAL, listOf('T1'))
    answer(REMOTE, listOf('T1'))
    await signedIn([machine()])
    expect(terminalsOf('local')).toEqual({
      terminals: [aTerminal('T1')],
      offline: false,
      supported: true,
    })

    send('terminal.added', aTerminal('T2'), 'a')
    send('terminal.updated', aTerminal('T1', { name: 'build' }), 'a')
    send('terminal.patch', { id: 'T1', busy: true }, 'a')
    send('terminal.patch', { id: 'T1', lastTypedAt: 7 }, 'a')
    const folder = { ...aTerminal('T1').folder, branch: 'main' }
    send('terminal.patch', { id: 'T1', folder }, 'a')
    expect(terminalsOf('a').terminals).toEqual([
      aTerminal('T1', { name: 'build', busy: true, lastTypedAt: 7, folder }),
      aTerminal('T2'),
    ])
    send('terminal.removed', { id: 'T2' }, 'a')
    expect(idsOf('a')).toEqual(['T1'])
    expect(terminalsOf('local').terminals).toEqual([aTerminal('T1')])
  })

  it('keep what the events told while they were read', async () => {
    await signedIn([machine()])
    const reading = later()
    answer(REMOTE, reading.reply)
    send('machine.resync', { id: 'a' })
    await flush()
    send('terminal.removed', { id: 'T1' }, 'a')
    send('terminal.added', aTerminal('T3'), 'a')
    reading.give(listOf('T1', 'T2'))
    await flush()
    expect(idsOf('a')).toEqual(['T2', 'T3'])
  })

  it('of an offline machine are the ones kept, and are read again when it is back', async () => {
    answer(REMOTE, ok({ terminals: [aTerminal('T1')], offline: true }))
    await signedIn([machine({ state: 'offline' })])
    expect(terminalsOf('a')).toMatchObject({ offline: true, supported: true })
    expect(idsOf('a')).toEqual(['T1'])

    send('machine.state', { ...machine() })
    expect(terminalsOf('a').offline).toBe(false)
    answer(REMOTE, listOf('T2'))
    send('machine.resync', { id: 'a' })
    await flush()
    expect(idsOf('a')).toEqual(['T2'])
  })

  it.each(['offline', 'connecting'] as const)(
    'of a machine that is %s since the Hub started are the ones kept',
    async (state) => {
      answer(REMOTE, ok({ terminals: [aTerminal('T1')], offline: true }))
      await signedIn([machine({ state, features: [] })])
      expect(idsOf('a')).toEqual(['T1'])
    },
  )

  it('are not asked of a machine without terminals, until it has them', async () => {
    await signedIn([machine({ features: [] })])
    expect(terminalsOf('a')).toEqual({ terminals: null, offline: false, supported: false })
    expect(asked(REMOTE)).toBe(0)

    answer(REMOTE, listOf('T1'))
    send('machine.state', { ...machine() })
    await flush()
    expect(terminalsOf('a').supported).toBe(true)
    expect(idsOf('a')).toEqual(['T1'])
  })

  it('are dropped when the page locks and read again when it is unlocked', async () => {
    answer(LOCAL, listOf('T1'))
    session.phase = 'ready'
    session.signedIn = true
    const scope = effectScope()
    scope.run(watchSignIn)
    await flush()
    const events = lastSocket()
    lockState.locked = true
    await nextTick()
    expect(terminalsOf('local').terminals).toBeNull()
    events.serverSend({ seq: 101, type: 'terminal.added', session: null, data: aTerminal('T9') })
    expect(terminalsOf('local').terminals).toBeNull()

    lockState.locked = false
    await flush()
    expect(idsOf('local')).toEqual(['T1'])
    scope.stop()
  })
})

describe('starting and ending a terminal', () => {
  it('gives the terminal that was started and lists it', async () => {
    await signedIn()
    answer('POST /api/terminals', { status: 201, body: aTerminal('T1') })
    expect(await startTerminal('local', 'bash', '/w')).toEqual(aTerminal('T1'))
    expect(JSON.parse(calls.find((c) => c.method === 'POST')!.body!)).toEqual({
      shell: 'bash',
      cwd: '/w',
    })
    expect(idsOf('local')).toEqual(['T1'])

    answer('POST /api/terminals', error(400, 'SHELL_NOT_FOUND', 'No such shell.'))
    await expect(startTerminal('local', 'x', '/w')).rejects.toMatchObject({
      code: 'SHELL_NOT_FOUND',
    })
  })

  it('says which programs are running, and ends it when forced', async () => {
    answer(LOCAL, listOf('T1'))
    await signedIn()
    const refused = (status: number, code: string) => ({
      status,
      body: { error: { code, message: 'no', programs: ['vim', 'node'] } },
    })
    answer('DELETE /api/terminals/T1', refused(409, 'TERMINAL_BUSY'))
    expect(await endTerminal('local', 'T1', false)).toEqual({ busy: ['vim', 'node'] })

    answer('DELETE /api/terminals/T1?force=1', refused(500, 'TERMINAL_END_FAILED'))
    await expect(endTerminal('local', 'T1', true)).rejects.toMatchObject({
      code: 'TERMINAL_END_FAILED',
      programs: ['vim', 'node'],
    })
    expect(session.phase).toBe('ready')
    expect(idsOf('local')).toEqual(['T1'])

    answer('DELETE /api/terminals/T1?force=1', { status: 204 })
    expect(await endTerminal('local', 'T1', true)).toBe('ended')
    expect(idsOf('local')).toEqual([])
  })

  it('takes one that is already gone for ended', async () => {
    answer(LOCAL, listOf('T1'))
    await signedIn()
    answer('DELETE /api/terminals/T1', error(404, 'TERMINAL_NOT_FOUND', 'gone'))
    expect(await endTerminal('local', 'T1', false)).toBe('ended')
    expect(idsOf('local')).toEqual([])
  })

  it('keeps what an event told of a launch over its later answer', async () => {
    answer(LOCAL, listOf('T1'))
    await signedIn()
    const taken = aTerminal('T1', { name: 'taken' })
    await replaceLaunched('local', 'T1', () => Promise.resolve(taken))
    expect(terminalsOf('local').terminals).toEqual([taken])

    const ended = aTerminal('T1', { state: 'ended', endReason: 'exit' })
    await replaceLaunched('local', 'T1', () => {
      send('terminal.updated', ended)
      return Promise.resolve(taken)
    })
    expect(terminalsOf('local').terminals).toEqual([ended])
  })

  it('knows its own by the launches of this Hub, like a conversation', async () => {
    answer('GET /api/launches', ok({ owners: ['mine'] }))
    await signedIn([machine()])
    expect(isOwnTerminal(aTerminal('T1'), 'local')).toBe(true)
    expect(isOwnTerminal(aTerminal('T1', { owner: 'mine' }), 'a')).toBe(true)
    expect(isOwnTerminal(aTerminal('T1', { owner: 'theirs' }), 'a')).toBe(false)
  })
})
