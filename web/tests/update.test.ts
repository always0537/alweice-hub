import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  startUpdate,
  type BackgroundKind,
  type Session,
  type Terminal,
  type UpdateResult,
} from '../src/api'
import { page } from '../src/localUpdate'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { resetSessions, startSessions } from '../src/sessions'
import { hideToast } from '../src/toast'
import { ui } from '../src/ui'
import { canUpdate, localHasUpdate } from '../src/update'
import {
  answer,
  aTerminal,
  calls,
  error,
  lastSocket,
  later,
  openSection,
  sessionOf,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
import {
  failedResult,
  flush,
  type Listed,
  localHub,
  machine,
  machineList,
  ok,
  openHub,
  sayHello,
  send,
} from './update-helpers'

useFakeCore()

afterEach(() => {
  vi.useRealTimers()
})

async function signedIn(machines: Listed[], over: Record<string, unknown> = {}) {
  session.phase = 'ready'
  session.signedIn = true
  answer('GET /api/machines', machineList(machines, over))
  for (const m of machines) {
    answer(`GET /api/machines/${m.id}/api/sessions`, ok({ sessions: [], seq: 0, run: `R-${m.id}` }))
    answer(`GET /api/machines/${m.id}/api/agents`, ok({ agents: [] }))
  }
  await startSessions()
  await sayHello(machines)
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
    const batch = { id: 'B1', local: false, machines: ['a'], started: true }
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
    expect(machinesState.updates.a!.hasUpdate).toBe(true)
    await vi.advanceTimersByTimeAsync(999)
    expect(machineReads()).toHaveLength(before)
    const batch = { id: 'B2', local: false, machines: ['a'], started: true }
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

async function openDialog(...hub: Parameters<typeof openHub>) {
  await openHub(...hub)
  await openSection('machines')
}

const row = (id: string) => wrapper.get(`[data-test=machine][data-id="${id}"]`)
const question = () => wrapper.get('[data-test=update-question]')
const lines = () => question().findAll('[data-test=update-line]').map((l) => l.text())
const posts = () =>
  calls
    .filter((c) => c.method === 'POST' && c.path === '/api/update')
    .map((c) => JSON.parse(c.body!))
describe('looking for a new release (PRD-61)', () => {
  const checks = () => calls.filter((c) => c.path === '/api/update/check')
  const hasButton = () => row('a').find('[data-test=machine-update]').exists()
  const passSecond = async () => {
    await vi.advanceTimersByTimeAsync(1000)
    await flush()
  }

  it('opening the dialog has the core look; what it finds shows, without holding it up', async () => {
    const check = later()
    answer('POST /api/update/check', check.reply)
    await openDialog([machine('a')], { latest: '0.8.0' })
    expect(checks()).toHaveLength(1)
    expect(hasButton()).toBe(false)

    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    answer('GET /api/machines', machineList([machine('a', { hasUpdate: true })]))
    check.give({ status: 204 })
    await flush()
    await passSecond()
    expect(hasButton()).toBe(true)
  })

  it('Reconnect has it look again, for a release made while the dialog was open', async () => {
    answer('POST /api/update/check', 'network-error', { status: 204 })
    await openDialog([machine('a')], { latest: '0.8.0' })
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    answer('POST /api/machines/a/connect', { status: 202, body: {} })
    answer('GET /api/machines', machineList([machine('a', { hasUpdate: true })]))
    await row('a').get('[data-test=machine-reconnect]').trigger('click')
    await flush()
    expect(checks()).toHaveLength(2)
    await passSecond()
    expect(hasButton()).toBe(true)
  })

  it('a check that fails changes nothing and says nothing', async () => {
    answer('POST /api/update/check', 'network-error')
    await openDialog([machine('a', { hasUpdate: true })])
    expect(hasButton()).toBe(true)
    expect(session.phase).toBe('ready')
    expect(wrapper.find('[data-test=machine-error]').exists()).toBe(false)
  })
})

describe('asking before an update (PRD35-S5)', () => {
  it('names the Hub that restarts and the conversations an older one ends (V11)', async () => {
    const states = ['running', 'running', 'waiting', 'ended'] as const
    await openDialog([machine('a', { hasUpdate: true })], {}, {
      a: states.map((state, i) => sessionOf(`S${i}`, { state })),
    })
    answer('POST /api/update', { status: 202, body: { local: false, machines: ['a'] } })

    const updateBtn = row('a').get('[data-test=machine-update]')
    await updateBtn.trigger('click')
    expect(question().get('[data-test=update-question-title]').text()).toBe('Update Alweice Hub')
    expect(document.activeElement).toBe(question().get('[data-test=update-confirm]').element)
    expect(question().find('[data-test=update-local-first]').exists()).toBe(false)
    expect(lines()).toEqual([
      'Alweice Hub on box-a restarts. 3 conversations are running; the update ends them.',
    ])
    await question().get('[data-test=update-cancel]').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=update-question]').exists()).toBe(false)
    expect(posts()).toEqual([])
    expect(document.activeElement).toBe(row('a').get('[data-test=machine-update]').element)

    await row('a').get('[data-test=machine-update]').trigger('click')
    await question().get('[data-test=update-confirm]').trigger('click')
    await settle()
    expect(posts()).toEqual([{ local: false, machines: ['a'] }])
    expect(wrapper.find('[data-test=update-question]').exists()).toBe(false)
  })

  it('says this computer is updated first when it is behind (V12)', async () => {
    await openDialog([machine('a', { hasUpdate: true })], localHub({ hasUpdate: true }), {
      local: [sessionOf('L1', { state: 'running', turnRunning: true }), sessionOf('L2')],
    })
    await row('a').get('[data-test=machine-update]').trigger('click')
    expect(question().get('[data-test=update-local-first]').text()).toBe(
      'This computer is updated to 0.9.0 first.',
    )
    expect(lines()).toEqual([
      'Alweice Hub on This computer restarts. This page loses its connection until Alweice Hub on this computer is back. 1 conversation is working. The Hub asks it to stop first, and it continues after the update.',
      'Alweice Hub on box-a restarts.',
    ])
  })

  const idle = (id: string) => sessionOf(id, { state: 'running' })
  const working = (id: string) => sessionOf(id, { state: 'running', turnRunning: true })
  const background = (id: string, kind: BackgroundKind) =>
    sessionOf(id, {
      state: 'running',
      background: [{ id: `${id}-1`, kind, description: 'x', startedAt: null }],
    })
  const GENTLE = ['gentle-update']
  const restarts = 'Alweice Hub on box-a restarts.'
  const one =
    '1 conversation is working. The Hub asks it to stop first, and it continues after the update.'
  const two =
    '2 conversations are working. The Hub asks them to stop first, and they continue after the update.'

  it.each<[string, Session[], string]>([
    ['two working, one idle', [working('S1'), working('S2'), idle('S3')], `${restarts} ${two}`],
    ['one working', [working('S1'), idle('S2')], `${restarts} ${one}`],
    ['none working', [idle('S1'), sessionOf('S2')], restarts],
    ['only schedules', [background('S1', 'scheduled')], restarts],
    ['a shell runs', [background('S1', 'shell')], `${restarts} ${one}`],
    ['waits for an answer', [sessionOf('S1', { state: 'waiting' })], `${restarts} ${one}`],
  ])('says how many conversations are asked to stop first: %s', async (_name, sessions, line) => {
    await openDialog([machine('a', { hasUpdate: true, features: GENTLE })], {}, { a: sessions })
    await row('a').get('[data-test=machine-update]').trigger('click')
    expect(lines()).toEqual([line])
  })

  it('says for each Hub how many terminals running a command it ends', async () => {
    const has = (path: string, ...terminals: Terminal[]) =>
      answer(`GET ${path}/api/terminals`, ok({ terminals }))
    const busy = (id: string) => aTerminal(id, { busy: true })
    has('', busy('T1'), aTerminal('T2'))
    has('/api/machines/a', busy('T3'), busy('T4'), aTerminal('T5', { state: 'ended', busy: true }))
    has('/api/machines/b', aTerminal('T6'))
    const terminals = { hasUpdate: true, features: [...GENTLE, 'terminals'] }
    await openDialog(
      [machine('a', terminals), machine('b', terminals)],
      localHub({ hasUpdate: true }),
      { a: [working('S1')] },
    )
    await wrapper.get('[data-test=machine-update-all]').trigger('click')
    await settle()
    expect(lines()).toEqual([
      'Alweice Hub on This computer restarts. This page loses its connection until Alweice Hub on this computer is back. 1 terminal is running a command; the update ends it.',
      `Alweice Hub on box-a restarts. ${one} 2 terminals are running commands; the update ends them.`,
      'Alweice Hub on box-b restarts.',
    ])
  })

  it('counts for each Hub by itself when it updates all', async () => {
    const transfer = {
      id: 'T1',
      op: 'copy',
      from: 'a',
      to: 'local',
      dest: '/in',
      name: 'data',
      state: 'running',
    }
    answer('GET /api/transfers', ok({ transfers: [transfer] }))
    await openDialog(
      [
        machine('a', { hasUpdate: true, features: GENTLE }),
        machine('b', { hasUpdate: true }),
      ],
      localHub({ hasUpdate: true }),
      {
        local: [working('L1'), idle('L2')],
        a: [working('A1'), working('A2')],
        b: [idle('B1'), idle('B2')],
      },
    )
    await wrapper.get('[data-test=machine-update-all]').trigger('click')
    await settle()
    expect(lines()).toEqual([
      `Alweice Hub on This computer restarts. This page loses its connection until Alweice Hub on this computer is back. ${one}`,
      `Alweice Hub on box-a restarts. ${two}`,
      'Alweice Hub on box-b restarts. 2 conversations are running; the update ends them.',
    ])
    expect(question().get('[data-test=update-transfers]').text()).toBe(
      '1 transfer will pause and continue after the update.',
    )
  })

  it('updates all that can be, after asking (V13)', async () => {
    await openDialog(
      [
        machine('a', { hasUpdate: true }),
        machine('b', { hasUpdate: true, state: 'offline', reason: 'unreachable' }),
        machine('c', { hasUpdate: true, compatible: false, remoteApi: 2 }),
        machine('d'),
      ],
      localHub({ hasUpdate: true }),
    )
    answer('POST /api/update', { status: 202, body: { local: true, machines: ['a'] } })
    const all = wrapper.get('[data-test=machine-update-all]')
    expect(all.text()).toBe('Update all')
    await all.trigger('click')
    expect(lines()).toEqual([
      'Alweice Hub on This computer restarts. This page loses its connection until Alweice Hub on this computer is back.',
      'Alweice Hub on box-a restarts.',
    ])
    await question().get('[data-test=update-confirm]').trigger('click')
    await settle()
    expect(posts()).toEqual([{ local: true, machines: ['a'] }])
  })

  it.each<[string, UpdateResult]>([
    ['prepares', { status: 'running', phase: 'preparing' }],
    ['waits', { status: 'waiting', to: '0.9.0', for: null, sessions: [] }],
  ])('leaves what already %s out of Update all', async (_name, update) => {
    await openDialog(
      [machine('a', { hasUpdate: true, update }), machine('b', { hasUpdate: true })],
      localHub({ hasUpdate: true, update }),
    )
    answer('POST /api/update', { status: 202, body: { local: true, machines: ['b'] } })
    const all = () => wrapper.find('[data-test=machine-update-all]')
    expect(all().attributes('disabled')).toBeUndefined()
    await all().trigger('click')
    await question().get('[data-test=update-confirm]').trigger('click')
    await settle()
    expect(posts()).toEqual([{ local: false, machines: ['b'] }])
    await send('machine.update', { id: 'b', ...update })
    expect(all().exists()).toBe(false)
  })

  it('has no Update all when nothing has a newer version (V13)', async () => {
    await openDialog([machine('a'), machine('b', { compatible: false, remoteApi: 2 })])
    expect(wrapper.find('[data-test=machine-update-all]').exists()).toBe(false)
  })

  it('shows the core refusing an update in the question (V14)', async () => {
    await openDialog([machine('a', { hasUpdate: true })])
    answer(
      'POST /api/update',
      error(409, 'UPDATE_RUNNING', 'busy'),
      error(503, 'MACHINE_OFFLINE', 'offline'),
      error(400, 'NOTHING_TO_UPDATE', 'nothing'),
      error(424, 'UPDATE_START_FAILED', 'boom'),
      error(404, 'MACHINE_NOT_FOUND', 'No machine a.'),
    )
    await row('a').get('[data-test=machine-update]').trigger('click')
    const shown: string[][] = []
    for (let i = 0; i < 5; i++) {
      await question().get('[data-test=update-confirm]').trigger('click')
      await settle()
      shown.push(question().get('[data-test=update-error]').findAll('span').map((s) => s.text()))
      expect(session.phase).toBe('ready')
    }
    expect(shown).toEqual([
      ['An update is running. Wait for it to finish.'],
      ['This machine is offline.'],
      ['Nothing to update.'],
      ['Update failed', 'boom'],
      ['No machine a.'],
    ])
  })
})

describe('the transfers an update pauses (PRD39-S7)', () => {
  const going = (id: string, from: string, to: string, state = 'running') => ({
    id,
    op: 'copy',
    from,
    to,
    dest: '/in',
    name: 'data',
    count: 1,
    state,
    wait: null,
    files: 1,
    doneFiles: 0,
    bytes: 1,
    doneBytes: 0,
    speed: null,
    eta: null,
    failed: 0,
    at: 1,
    ended: null,
  })
  const listed = (...list: unknown[]) => answer('GET /api/transfers', ok({ transfers: list }))
  const pauses = () => question().find('[data-test=update-transfers]')

  it('says how many pause when this computer updates (V14)', async () => {
    listed(
      going('T1', 'm1', 'local'),
      going('T2', 'local', 'm2', 'queued'),
      going('T3', 'm1', 'm2', 'done'),
    )
    await openDialog([machine('m1'), machine('m2')], localHub({ hasUpdate: true }))
    await wrapper.get('[data-test=machine-local-update]').trigger('click')
    await settle()
    expect(pauses().text()).toBe('2 transfers will pause and continue after the update.')
  })

  it('says one transfer (V14)', async () => {
    listed(going('T1', 'm1', 'local', 'waiting'))
    await openDialog([machine('m1')], localHub({ hasUpdate: true }))
    await wrapper.get('[data-test=machine-local-update]').trigger('click')
    await settle()
    expect(pauses().text()).toBe('1 transfer will pause and continue after the update.')
  })

  it('counts only those through the machines updated, each once (V14)', async () => {
    listed(going('T1', 'm1', 'local'), going('T2', 'm2', 'local'), going('T3', 'm3', 'local'))
    await openDialog([machine('m1', { hasUpdate: true }), machine('m2'), machine('m3')])
    await row('m1').get('[data-test=machine-update]').trigger('click')
    await settle()
    expect(pauses().text()).toBe('1 transfer will pause and continue after the update.')
  })

  it('counts a transfer between two machines updated once (V14)', async () => {
    listed(going('T1', 'm1', 'm2'))
    await openDialog([machine('m1', { hasUpdate: true }), machine('m2', { hasUpdate: true })])
    await wrapper.get('[data-test=machine-update-all]').trigger('click')
    await settle()
    expect(pauses().text()).toBe('1 transfer will pause and continue after the update.')
  })

  it('counts every one when this computer goes first (V14)', async () => {
    listed(going('T1', 'm2', 'local'), going('T2', 'm3', 'local'))
    await openDialog(
      [machine('m1', { hasUpdate: true }), machine('m2'), machine('m3')],
      localHub({ hasUpdate: true }),
    )
    await row('m1').get('[data-test=machine-update]').trigger('click')
    await settle()
    expect(pauses().text()).toBe('2 transfers will pause and continue after the update.')
  })

  it('says nothing when none would pause (V14)', async () => {
    listed(going('T1', 'm1', 'local', 'done'), going('T2', 'm2', 'local'))
    await openDialog([machine('m1', { hasUpdate: true }), machine('m2')])
    await row('m1').get('[data-test=machine-update]').trigger('click')
    await settle()
    expect(lines()).toEqual(['Alweice Hub on box-m1 restarts.'])
    expect(pauses().exists()).toBe(false)
  })
})

describe('a batch summary (PRD35-S5)', () => {
  const batchText = () => wrapper.get('[data-test=machines-batch]').text()

  it('says Updating… until each machine has its result, then how it went (V15)', async () => {
    const batch = { id: 'B1', local: false, machines: ['a', 'b', 'c'], started: true }
    await openDialog(
      [
        machine('a', { update: { status: 'running' } }),
        machine('b', { update: { status: 'running' } }),
        machine('c', { update: { status: 'running' } }),
      ],
      { batch },
    )
    expect(batchText()).toBe('Updating…')
    const done = [
      machine('a', { update: { status: 'done', from: '0.8.0', to: '0.9.0' } }),
      machine('b', { update: { status: 'up_to_date', version: '0.9.0' } }),
      machine('c', { update: failedResult('boom') }),
    ]
    answer('GET /api/machines', machineList(done, { batch }))
    await send('machine.update', { id: 'a', status: 'done', from: '0.8.0', to: '0.9.0' })
    await send('machine.update', { id: 'b', status: 'up_to_date', version: '0.9.0' })
    expect(batchText()).toBe('Updating…')
    await send('machine.update', { id: 'c', ...failedResult('boom') })
    expect(batchText()).toBe('Updated 1. Already up to date: 1. Failed: box-c.')
  })

  it('is not over while one of them still waits, and names those canceled', async () => {
    const batch = { id: 'B1', local: true, machines: ['a', 'b'], started: true }
    const canceled = { status: 'canceled' } as const
    const done = { status: 'done', from: '0.8.0', to: '0.9.0' } as const
    const waits: UpdateResult = { status: 'waiting', to: '0.9.0', for: null, sessions: [] }
    const machines = (b: UpdateResult) => [
      machine('a', { name: 'gpu', update: canceled }),
      machine('b', { update: b }),
    ]
    const rest = { batch, ...localHub({ update: canceled }) }
    await openDialog(machines(waits), rest)
    expect(batchText()).toBe('Updating…')
    answer('GET /api/machines', machineList(machines(done), rest))
    await send('machine.update', { id: 'b', ...done })
    expect(batchText()).toBe('Updated 1. Canceled: This computer, gpu.')
  })

  it('counts a machine not started yet as still to come (V15b)', async () => {
    const batch = { id: 'B1', local: true, machines: ['a'], started: false }
    const localDone = localHub({ update: { status: 'done', from: '0.8.0', to: '0.9.0' } })
    await openDialog([machine('a')], { batch, ...localDone })
    expect(batchText()).toBe('Updating…')
    answer(
      'GET /api/machines',
      machineList([machine('a', { update: { status: 'done', from: '0.8.0', to: '0.9.0' } })], {
        batch,
        ...localDone,
      }),
    )
    await send('machine.update', { id: 'a', status: 'running' })
    expect(batchText()).toBe('Updating…')
    await send('machine.update', { id: 'a', status: 'done', from: '0.8.0', to: '0.9.0' })
    expect(batchText()).toBe('Updated 2.')
  })

  it('leaves out a machine whose connection was lost while it updated', async () => {
    const batch = { id: 'B1', local: false, machines: ['a', 'b'], started: true }
    const running = { update: { status: 'running' } as UpdateResult }
    answer('POST /api/update/check', 'network-error')
    await openDialog([machine('a', running), machine('b', running)], { batch })
    expect(batchText()).toBe('Updating…')
    const lost = [
      machine('a', { update: { status: 'done', from: '0.8.0', to: '0.9.0' } }),
      machine('b', { state: 'offline', reason: 'disconnected', update: null }),
    ]
    answer('GET /api/machines', machineList(lost, { batch }))
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await send('machine.update', { id: 'a', status: 'done', from: '0.8.0', to: '0.9.0' })
    await send('machine.state', { id: 'b', state: 'offline', reason: 'disconnected' })
    await vi.runOnlyPendingTimersAsync()
    await flush()
    expect(batchText()).toBe('Updated 1.')
  })

  it('says nothing once no machine of it has a result, and what came back after', async () => {
    const batch = { id: 'B1', local: false, machines: ['a'], started: true }
    await openDialog([machine('a', { state: 'offline', reason: 'disconnected' })], { batch })
    expect(wrapper.find('[data-test=machines-batch]').exists()).toBe(false)
    await send('machine.update', { id: 'a', status: 'done', from: '0.8.0', to: '0.9.0' })
    expect(batchText()).toBe('Updated 1.')
  })

  it('says this computer failed when the rest was left alone (V15b)', async () => {
    const batch = { id: 'B1', local: true, machines: ['a'], started: false }
    await openDialog([machine('a')], {
      batch,
      ...localHub({ update: failedResult('Update failed at download: no network') }),
    })
    const spans = wrapper.get('[data-test=machines-batch]').findAll('span')
    expect(spans.map((s) => s.text())).toEqual([
      "Couldn't update this computer",
      'Update failed at download: no network',
    ])
  })
})

describe('waiting for this computer to update (PRD35-S5)', () => {
  const fakeTimers = () => vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  const waitLayer = () => wrapper.find('[data-test=local-updating]')

  async function updateThisComputer() {
    answer('POST /api/update', { status: 202, body: { local: true, machines: [] } })
    await wrapper.get('[data-test=machine-local-update]').trigger('click')
    await question().get('[data-test=update-confirm]').trigger('click')
    await settle()
    await send('machine.update', { id: 'local', status: 'running', phase: 'preparing' })
    await send('machine.update', { id: 'local', status: 'running', phase: 'installing' })
  }

  it('covers the app, stays quiet while the core is gone, and reloads for a new one (V16)', async () => {
    await openDialog([machine('a')], localHub({ hasUpdate: true }))
    const reload = vi.spyOn(page, 'reload').mockImplementation(() => {})
    answer(
      'GET /api/hub',
      ok({ api: 1, version: '0.8.0', pid: 1 }),
      'network-error',
      ok({ api: 1, version: '0.9.0', pid: 2 }),
    )
    fakeTimers()
    await updateThisComputer()

    expect(ui.dialog).toBe('none')
    expect(waitLayer().attributes('open')).toBeDefined()
    expect(waitLayer().text()).toBe(
      'Updating this computer… The page reloads when Alweice Hub is back.',
    )
    expect(waitLayer().element.contains(document.activeElement)).toBe(true)

    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(session.phase).toBe('ready')
    expect(reload).not.toHaveBeenCalled()
    expect(waitLayer().exists()).toBe(true)
    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(reload).toHaveBeenCalledOnce()
    expect(calls.filter((c) => c.path === '/api/hub').length).toBeGreaterThanOrEqual(3)
  })

  it('reloads when the new core answers that this browser is locked (V16)', async () => {
    await openDialog([machine('a')], localHub({ hasUpdate: true }))
    const reload = vi.spyOn(page, 'reload').mockImplementation(() => {})
    answer(
      'GET /api/hub',
      ok({ api: 1, version: '0.8.0', pid: 1 }),
      error(423, 'LOCKED', 'This device is locked.'),
    )
    fakeTimers()
    await updateThisComputer()
    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(reload).toHaveBeenCalledOnce()
  })

  it('ends the wait when the same core says how it went (V17)', async () => {
    await openDialog([machine('a')], localHub({ hasUpdate: true }))
    const settingsBtn = wrapper.get('[data-test=settings]').element
    const reload = vi.spyOn(page, 'reload').mockImplementation(() => {})
    fakeTimers()
    answer('GET /api/machines', machineList([machine('a')], localHub({ update: { status: 'running' } })))
    await updateThisComputer()
    expect(waitLayer().exists()).toBe(true)
    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(waitLayer().exists()).toBe(true)

    answer(
      'GET /api/machines',
      machineList([machine('a')], localHub({ update: { status: 'up_to_date', version: '0.8.0' } })),
    )
    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(waitLayer().exists()).toBe(false)
    expect(document.activeElement).toBe(settingsBtn)
    expect(wrapper.get('[data-test=toast]').text()).toBe('Already up to date')
    expect(reload).not.toHaveBeenCalled()
  })

  it('says this computer failed to update when it did (V17)', async () => {
    await openDialog([machine('a')], localHub({ hasUpdate: true }))
    fakeTimers()
    answer(
      'GET /api/machines',
      machineList([machine('a')], localHub({ update: failedResult('Update failed at download: x') })),
    )
    await updateThisComputer()
    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(waitLayer().exists()).toBe(false)
    expect(wrapper.get('[data-test=toast]').element.textContent?.trim()).toBe(
      "Couldn't update this computer\nUpdate failed at download: x",
    )
  })

  it('ends the wait when signed out meanwhile', async () => {
    await openDialog([machine('a')], localHub({ hasUpdate: true }))
    fakeTimers()
    answer('GET /api/hub', ok({ api: 1, version: '0.8.0', pid: 1 }), error(401, 'SIGNED_OUT', 'no'))
    await updateThisComputer()
    expect(waitLayer().exists()).toBe(true)
    await vi.advanceTimersByTimeAsync(2000)
    await flush()
    expect(session.signedIn).toBe(false)
    expect(waitLayer().exists()).toBe(false)
  })

  it('says once loaded again that this computer was updated (V18)', async () => {
    fakeTimers()
    await openDialog(
      [],
      localHub({ version: '0.9.0', update: { status: 'done', from: '0.8.0', to: '0.9.0' } }),
    )
    const toast = wrapper.get('[data-test=toast]')
    expect(toast.text()).toBe('This computer was updated to 0.9.0')
    expect(toast.element.closest('[role=status]')).not.toBeNull()
    expect(toast.element.contains(document.activeElement)).toBe(false)
    expect(wrapper.get('[data-test=machine-local-result]').text()).toBe(
      'This computer was updated to 0.9.0',
    )
    await vi.advanceTimersByTimeAsync(5000)
    await flush()
    expect(wrapper.find('[data-test=toast]').exists()).toBe(false)
  })

  it('says it once per update, not on every load after it (V18)', async () => {
    const done = localHub({ version: '0.9.0', update: { status: 'done', from: '0.8.0', to: '0.9.0' } })
    await openDialog([], done)
    expect(wrapper.find('[data-test=toast]').exists()).toBe(true)
    wrapper.unmount()
    hideToast()
    resetSessions()
    await openDialog([], done)
    expect(wrapper.find('[data-test=toast]').exists()).toBe(false)
  })

  it('says nothing after loading when there was no update (V18)', async () => {
    await openDialog([], localHub())
    expect(wrapper.find('[data-test=toast]').exists()).toBe(false)
  })
})
