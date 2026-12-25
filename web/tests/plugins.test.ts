// The plugins of a machine (PRD-53 I4): the requests, and when what was read is read again.
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SLOW_TIMEOUT_MS, TIMEOUT_MS } from '../src/api'
import { startEvents, stopEvents } from '../src/events'
import {
  addMarketplace,
  checkPlugins,
  followPlugins,
  installPlugin,
  listPluginJobs,
  listPlugins,
  type MarketplaceCheck,
  movePlugin,
  type PluginJob,
  type PluginList,
  type PluginsFollowed,
  refreshMarketplace,
  removeMarketplace,
  removePlugin,
  settlePlugin,
  switchPlugin,
  updatePlugin,
} from '../src/plugins'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { answer, calls, error, lastSocket, later, useFakeCore } from './harness'

useFakeCore()

const LIST = 'GET /api/plugins'
const JOBS = 'GET /api/plugins/jobs'

const job = (id: string, over: Partial<PluginJob> = {}): PluginJob => ({
  id,
  kind: 'install',
  plugin: 'jira',
  marketplace: 'M1',
  agent: null,
  url: null,
  state: 'running',
  step: 'installing',
  error: null,
  failures: [],
  ...over,
})
const listed = (over: Partial<PluginList> = {}) => ({
  status: 200,
  body: { git: true, agents: [], marketplaces: [], plugins: [], outside: [], jobs: [], ...over },
})
const jobsAre = (...jobs: PluginJob[]) => ({ status: 200, body: { jobs } })
const accepted = { status: 202, body: { job: 'J1' } }

const asked = () => calls.map((c) => `${c.method} ${c.path}`)

describe('calls', () => {
  it.each([
    ['local', ''],
    ['m 1', '/api/machines/m%201'],
  ])('go to machine %s', async (m, prefix) => {
    const other = m === 'local' ? TIMEOUT_MS : SLOW_TIMEOUT_MS
    const cases: [() => Promise<unknown>, string, string, unknown, number][] = [
      [() => listPlugins(m), 'GET', '/api/plugins', undefined, SLOW_TIMEOUT_MS],
      [() => listPluginJobs(m), 'GET', '/api/plugins/jobs', undefined, other],
      [
        () => addMarketplace(m, 'x/qa'),
        'POST',
        '/api/plugins/marketplaces',
        { url: 'x/qa' },
        other,
      ],
      [
        () => refreshMarketplace(m, 'M1'),
        'POST',
        '/api/plugins/marketplaces/M1/refresh',
        {},
        other,
      ],
      [() => removeMarketplace(m, 'M1'), 'DELETE', '/api/plugins/marketplaces/M1', undefined, other],
      [
        () => installPlugin(m, 'M1', 'a/b c'),
        'POST',
        '/api/plugins/installed',
        { marketplace: 'M1', plugin: 'a/b c' },
        SLOW_TIMEOUT_MS,
      ],
      [
        () => switchPlugin(m, 'a/b c', 'A1', false),
        'PUT',
        '/api/plugins/installed/a%2Fb%20c/agents/A1',
        { on: false },
        SLOW_TIMEOUT_MS,
      ],
      [
        () => removePlugin(m, 'a/b c'),
        'DELETE',
        '/api/plugins/installed/a%2Fb%20c',
        undefined,
        other,
      ],
      [() => checkPlugins(m), 'POST', '/api/plugins/check', {}, other],
      [
        () => updatePlugin(m, 'a/b c'),
        'POST',
        '/api/plugins/installed/a%2Fb%20c/update',
        {},
        SLOW_TIMEOUT_MS,
      ],
      [
        () => settlePlugin(m, 'a/b c', 'A1'),
        'POST',
        '/api/plugins/installed/a%2Fb%20c/agents/A1/settle',
        {},
        SLOW_TIMEOUT_MS,
      ],
      [
        () => movePlugin(m, 'M1', 'a/b c', ['A1', 'A2']),
        'POST',
        '/api/plugins/move',
        { marketplace: 'M1', plugin: 'a/b c', agents: ['A1', 'A2'] },
        SLOW_TIMEOUT_MS,
      ],
    ]
    const timer = vi.spyOn(globalThis, 'setTimeout')
    for (const [call, method, path, body, timeout] of cases) {
      const reply =
        method === 'GET'
          ? { status: 200, body: { ...listed().body, jobs: [job('J1')] } }
          : path.endsWith('/marketplaces/M1')
            ? { status: 204 }
            : path.endsWith('/check')
              ? { status: 202 }
              : accepted
      answer(`${method} ${prefix}${path}`, reply)
      timer.mockClear()
      const got = await call()
      const sent = calls.at(-1)!
      expect(`${sent.method} ${sent.path}`).toBe(`${method} ${prefix}${path}`)
      expect(sent.body === undefined ? undefined : JSON.parse(sent.body)).toEqual(body)
      expect(timer.mock.calls[0]![1]).toBe(timeout)
      if (reply === accepted) expect(got).toBe('J1')
    }
    timer.mockRestore()
  })
})

describe('following a machine', () => {
  let followed: PluginsFollowed
  let seq = 0

  beforeEach(() => {
    seq = 0
    session.signedIn = true
    startEvents(0, 'R')
    lastSocket().serverOpen()
  })
  afterEach(() => {
    followed.stop()
    stopEvents()
  })

  function send(type: string, data: unknown, machine = 'local') {
    lastSocket().serverSend({ machine, seq: ++seq, type, session: null, data })
  }
  const changed = (done: boolean, machine = 'local') => send('plugins.changed', { done }, machine)

  async function follow(m = 'local') {
    followed = followPlugins(m)
    await flushPromises()
    calls.length = 0
    return followed.state
  }

  describe('events', () => {
    it('reads only the jobs until one ended, then everything', async () => {
      answer(LIST, listed())
      const state = await follow()
      answer(JOBS, jobsAre(job('J1')))
      changed(false)
      await flushPromises()
      expect(asked()).toEqual([JOBS])
      expect(state.jobs).toEqual([job('J1')])

      calls.length = 0
      answer(LIST, listed({ git: false }))
      changed(true)
      await flushPromises()
      expect(asked()).toEqual([LIST])
      expect(state.jobs).toEqual([])
      expect(state.list!.git).toBe(false)
    })

    it('reads once more for all that came while it was reading', async () => {
      answer(LIST, listed())
      await follow()
      const first = later()
      answer(JOBS, first.reply, jobsAre())
      changed(false)
      changed(false)
      changed(false)
      changed(false)
      await flushPromises()
      expect(asked()).toEqual([JOBS])
      first.give(jobsAre())
      await flushPromises()
      expect(asked()).toEqual([JOBS, JOBS])
    })

    it('reads everything when one ended while the jobs were read', async () => {
      answer(LIST, listed())
      await follow()
      const first = later()
      answer(JOBS, first.reply)
      changed(false)
      changed(true)
      changed(false)
      first.give(jobsAre())
      await flushPromises()
      expect(asked()).toEqual([JOBS, LIST])
    })

    it('ignores other machines and other events', async () => {
      answer(LIST, listed())
      await follow()
      changed(true, 'm1')
      send('agent.changed', {})
      await flushPromises()
      expect(asked()).toEqual([])
    })

    it('follows another machine by its own events', async () => {
      answer('GET /api/machines/m1/api/plugins', listed())
      await follow('m1')
      changed(true)
      await flushPromises()
      expect(asked()).toEqual([])
      changed(true, 'm1')
      await flushPromises()
      expect(asked()).toEqual(['GET /api/machines/m1/api/plugins'])
    })
  })

  describe('checks', () => {
    const check = (over: Partial<MarketplaceCheck> = {}): MarketplaceCheck => ({
      marketplace: 'M1',
      checking: true,
      error: null,
      ...over,
    })
    const progress = (...checks: MarketplaceCheck[]) => ({ status: 200, body: { jobs: [], checks } })

    it('are read with the list, and with the jobs alone', async () => {
      answer(LIST, listed({ checks: [check()] }))
      const state = await follow()
      expect(state.checks).toEqual([check()])
      const failed = check({ checking: false, error: 'fatal: no' })
      answer(JOBS, progress(failed))
      changed(false)
      await flushPromises()
      expect(asked()).toEqual([JOBS])
      expect(state.checks).toEqual([failed])
    })

    it('are none for a Hub that does not say', async () => {
      answer(LIST, listed({ checks: [check()] }), listed())
      const state = await follow()
      answer(JOBS, jobsAre())
      changed(false)
      await flushPromises()
      expect(state.checks).toEqual([])
      changed(true)
      await flushPromises()
      expect(state.checks).toEqual([])
    })

    it('do not go on for ever when the list cannot be read', async () => {
      answer(LIST, listed({ checks: [check()] }), 'network-error')
      const state = await follow()
      answer(JOBS, progress())
      changed(true)
      await flushPromises()
      expect(asked()).toEqual([LIST, JOBS])
      expect(state.checks).toEqual([])
    })
  })

  describe('reads again after a gap', () => {
    it('of this machine', async () => {
      answer(LIST, listed())
      await follow()
      send('machine.resync', { id: 'm1' })
      await flushPromises()
      expect(asked()).toEqual([])
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([LIST])
    })

    it('of another machine', async () => {
      answer('GET /api/machines/m1/api/plugins', listed())
      await follow('m1')
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([])
      send('machine.resync', { id: 'm1' })
      await flushPromises()
      expect(asked()).toEqual(['GET /api/machines/m1/api/plugins'])
    })

    it('not once stopped, nor is a late answer taken', async () => {
      const first = later()
      answer(LIST, first.reply)
      const state = await follow()
      followed.stop()
      first.give(listed())
      changed(true)
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([])
      expect(state.list).toBeNull()
    })
  })

  it('says why there is no list, and keeps one it has', async () => {
    answer(LIST, error(500, 'INTERNAL', 'Something went wrong; see logs/core.log.'), listed())
    const state = await follow()
    expect(state.error).toBe('Something went wrong; see logs/core.log.')
    await followed.retry()
    expect(state.error).toBeNull()
    expect(state.list).not.toBeNull()

    answer(LIST, 'network-error')
    changed(true)
    await flushPromises()
    expect(state.error).toBeNull()
    expect(state.list).not.toBeNull()
    expect(session.phase).not.toBe('unreachable')
  })

  it('says that the core cannot be reached', async () => {
    answer(LIST, 'network-error')
    const state = await follow()
    expect(state.error).toBe(texts.unreachable)
  })

  it('goes on showing a job that worked until the list has what it did', async () => {
    answer(LIST, listed({ jobs: [job('J1')] }))
    const state = await follow()
    const whole = later()
    answer(LIST, whole.reply)
    answer(JOBS, jobsAre())
    changed(false)
    await flushPromises()
    expect(asked()).toEqual([JOBS, LIST])
    expect(state.jobs).toEqual([job('J1')])
    whole.give(listed())
    await flushPromises()
    expect(state.jobs).toEqual([])
  })

  it('goes on showing one that ended while everything was read', async () => {
    answer(LIST, listed({ jobs: [job('J1')] }))
    const state = await follow()
    const stale = later()
    const fresh = later()
    answer(LIST, stale.reply, fresh.reply)
    changed(true)
    changed(true)
    stale.give(listed())
    await flushPromises()
    expect(state.jobs).toEqual([job('J1')])
    fresh.give(listed())
    await flushPromises()
    expect(state.jobs).toEqual([])
  })

  it('lets go of a job that worked when the list cannot be read', async () => {
    answer(LIST, listed({ jobs: [job('J1'), job('J2', { plugin: 'docs' })] }), 'network-error')
    const state = await follow()
    answer(JOBS, jobsAre(job('J2', { plugin: 'docs' })))
    changed(false)
    await flushPromises()
    expect(state.jobs.map((j) => j.id)).toEqual(['J2'])
  })

  it('finds out that a job is over when only the jobs can be read', async () => {
    answer(LIST, listed({ jobs: [job('J1')] }), 'network-error')
    const state = await follow()
    answer(JOBS, jobsAre())
    changed(true)
    await flushPromises()
    expect(asked()).toEqual([LIST, JOBS, LIST])
    expect(state.jobs).toEqual([])
  })

  it('reads the jobs right after starting one, and everything when it is over already', async () => {
    answer(LIST, listed())
    await follow()
    answer(JOBS, jobsAre(job('J1')))
    await followed.started('J1')
    expect(asked()).toEqual([JOBS])
    calls.length = 0
    await followed.started('J2')
    expect(asked()).toEqual([JOBS, LIST])
  })
})
