// The paste jobs of each machine (PRD-38 I13): the list read once, kept up by `files.job`
// events, read again after missed events, and the calls that change a job.
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { effectScope } from 'vue'
import { ApiError, type MachineView } from '../src/api'
import { startEvents, stopEvents } from '../src/events'
import {
  answerJob,
  cancelJob,
  dismissJob,
  type Job,
  jobs,
  resetJobs,
  startJob,
} from '../src/files/jobs'
import { lockState } from '../src/lock'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { answer, calls, error, lastSocket, later, useFakeCore } from './harness'

useFakeCore()

const machine = (over: Partial<MachineView> = {}): MachineView => ({
  id: 'm1',
  name: 'm1',
  target: 'wc@m1',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.9.0',
  remoteApi: 1,
  features: ['files', 'files-manage'],
  ...over,
})

const job = (id: string, over: Partial<Job> = {}): Job => ({
  id,
  op: 'copy',
  dest: '/w/to',
  state: 'running',
  conflicts: [],
  done: 0,
  ok: 0,
  total: 2,
  bytes: 0,
  totalBytes: 10,
  current: null,
  results: [],
  at: 1,
  ...over,
})

const listed = (...list: Job[]) => ({ status: 200, body: { jobs: list } })
const keys = () => calls.map((c) => `${c.method} ${c.path}`)
const listReads = (prefix = '') => keys().filter((k) => k === `GET ${prefix}/api/files/jobs`).length

let seq = 0
function jobEvent(j: Job, machine = 'local') {
  lastSocket().serverSend({
    machine,
    seq: ++seq,
    type: 'files.job',
    session: null,
    data: { job: j },
  })
}

beforeEach(() => {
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
  resetJobs()
  stopEvents()
  machinesState.list = []
})

describe('jobs', () => {
  it('reads the list once, then follows the events', async () => {
    answer('GET /api/files/jobs', listed(job('J1')))
    const list = jobs('local')
    expect(jobs('local')).toBe(list)
    await flushPromises()
    expect(listReads()).toBe(1)
    expect(list.value.map((j) => j.id)).toEqual(['J1'])

    jobEvent(job('J1', { done: 1 }))
    jobEvent(job('J2'))
    expect(list.value.map((j) => [j.id, j.done])).toEqual([
      ['J1', 1],
      ['J2', 0],
    ])
    expect(listReads()).toBe(1)
  })

  it("leaves out other machines' events", async () => {
    machinesState.list = [machine()]
    answer('GET /api/files/jobs', listed())
    answer('GET /api/machines/m1/api/files/jobs', listed())
    const here = jobs('local')
    const there = jobs('m1')
    await flushPromises()
    jobEvent(job('J9'), 'm1')
    expect(here.value).toEqual([])
    expect(there.value.map((j) => j.id)).toEqual(['J9'])
  })

  it('keeps one job when its event comes before the answer that started it', async () => {
    answer('GET /api/files/jobs', listed())
    const list = jobs('local')
    await flushPromises()
    const started = later()
    answer('POST /api/files/jobs', started.reply)
    const p = startJob('local', 'copy', ['/w/a'], '/w/to')
    await flushPromises()
    jobEvent(job('J1', { state: 'running', done: 1 }))
    started.give({ status: 200, body: { job: job('J1', { state: 'checking' }) } })
    expect((await p).id).toBe('J1')
    expect(list.value).toHaveLength(1)
    expect(list.value[0]!.state).toBe('running')
    expect(JSON.parse(calls.at(-1)!.body!)).toEqual({
      op: 'copy',
      sources: ['/w/a'],
      dest: '/w/to',
    })
  })

  it('keeps an event that came while the list was read', async () => {
    const read = later()
    answer('GET /api/files/jobs', read.reply)
    const list = jobs('local')
    await flushPromises()
    jobEvent(job('J1', { state: 'done', done: 2 }))
    read.give(listed(job('J1', { state: 'running' })))
    await flushPromises()
    expect(list.value.map((j) => j.state)).toEqual(['done'])
  })

  it('reads again after a resync of this machine or of another one', async () => {
    machinesState.list = [machine()]
    answer('GET /api/files/jobs', listed())
    answer('GET /api/machines/m1/api/files/jobs', listed(), listed(job('J5')))
    jobs('local')
    const there = jobs('m1')
    await flushPromises()
    lastSocket().serverSend({ machine: 'local', seq: 50, type: 'resync', session: null, data: {} })
    lastSocket().serverSend({
      machine: 'local',
      seq: 51,
      type: 'machine.resync',
      session: null,
      data: { id: 'm1' },
    })
    await flushPromises()
    expect(listReads()).toBe(2)
    expect(listReads('/api/machines/m1')).toBe(2)
    expect(there.value.map((j) => j.id)).toEqual(['J5'])
  })

  it('reads again when the machine is connected again', async () => {
    machinesState.list = [machine()]
    answer('GET /api/machines/m1/api/files/jobs', listed(), listed(job('J5')))
    const there = jobs('m1')
    await flushPromises()
    machinesState.list = [machine({ state: 'offline' })]
    await flushPromises()
    expect(listReads('/api/machines/m1')).toBe(1)
    machinesState.list = [machine()]
    await flushPromises()
    expect(listReads('/api/machines/m1')).toBe(2)
    expect(there.value.map((j) => j.id)).toEqual(['J5'])
  })

  it('empties on locking and reads again on unlocking', async () => {
    answer('GET /api/files/jobs', listed(job('J1')))
    const list = jobs('local')
    await flushPromises()
    lockState.locked = true
    await flushPromises()
    expect(list.value).toEqual([])
    lockState.locked = false
    await flushPromises()
    expect(list.value.map((j) => j.id)).toEqual(['J1'])
    expect(listReads()).toBe(2)
  })

  it('refuses more than 1000 sources without asking', async () => {
    const sources = Array.from({ length: 1001 }, (_, i) => `/w/${i}`)
    const e = await startJob('local', 'move', sources, '/w/to').catch((x: unknown) => x)
    expect(e).toBeInstanceOf(ApiError)
    expect(e).toMatchObject({ code: 'TOO_MANY', message: 'Select at most 1000 items to paste.' })
    expect(texts.pasteTooMany(1000)).toBe('Select at most 1000 items to paste.')
    expect(calls).toHaveLength(0)
  })
})

describe('changing a job', () => {
  it('answers, cancels and dismisses', async () => {
    machinesState.list = [machine()]
    answer('GET /api/machines/m1/api/files/jobs', listed(job('J1', { state: 'asking' })))
    const list = jobs('m1')
    await flushPromises()
    answer('POST /api/machines/m1/api/files/jobs/J1/answer', {
      status: 200,
      body: { job: job('J1', { state: 'running' }) },
    })
    await answerJob('m1', 'J1', { 'a.txt': 'replace' })
    expect(JSON.parse(calls.at(-1)!.body!)).toEqual({ answers: { 'a.txt': 'replace' } })
    expect(list.value[0]!.state).toBe('running')

    answer('POST /api/machines/m1/api/files/jobs/J1/cancel', {
      status: 200,
      body: { job: job('J1') },
    })
    await cancelJob('m1', 'J1')
    expect(keys().at(-1)).toBe('POST /api/machines/m1/api/files/jobs/J1/cancel')
  })

  it('takes a finished job off the list at once, but not one still going', async () => {
    answer(
      'GET /api/files/jobs',
      listed(job('J1', { state: 'done' }), job('J2', { state: 'running' })),
    )
    const list = jobs('local')
    await flushPromises()
    answer('POST /api/files/jobs/J1/dismiss', { status: 200, body: {} })
    answer('POST /api/files/jobs/J2/dismiss', { status: 200, body: {} })
    await dismissJob('local', 'J1')
    expect(list.value.map((j) => j.id)).toEqual(['J2'])
    await dismissJob('local', 'J2')
    expect(list.value.map((j) => j.id)).toEqual(['J2'])
  })

  it.each([
    [409, 'JOB_NOT_ASKING'],
    [404, 'JOB_NOT_FOUND'],
  ])('reads the list again on %i %s, then throws', async (status, code) => {
    answer(
      'GET /api/files/jobs',
      listed(job('J1', { state: 'asking' })),
      listed(job('J1', { state: 'running' })),
    )
    const list = jobs('local')
    await flushPromises()
    answer('POST /api/files/jobs/J1/answer', error(status, code, 'No longer.'))
    const e = await answerJob('local', 'J1', { a: 'skip' }).catch((x: unknown) => x)
    expect(e).toBeInstanceOf(ApiError)
    expect((e as ApiError).code).toBe(code)
    expect(listReads()).toBe(2)
    expect(list.value[0]!.state).toBe('running')
  })
})

describe('a list first asked for by a component', () => {
  it('keeps following the sign-in after that component is gone', async () => {
    answer('GET /api/files/jobs', listed(job('J1')), listed(job('J2')))
    const scope = effectScope()
    const list = scope.run(() => jobs('local'))!
    await flushPromises()
    scope.stop()
    lockState.locked = true
    await flushPromises()
    expect(list.value).toEqual([])
    lockState.locked = false
    await flushPromises()
    expect(list.value.map((j) => j.id)).toEqual(['J2'])
  })
})
