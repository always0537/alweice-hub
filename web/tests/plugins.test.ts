// The plugins of a machine (PRD-53 I4, PRD-64): the requests, and when what was read is read again.
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SLOW_TIMEOUT_MS, TIMEOUT_MS } from '../src/api'
import { startEvents, stopEvents } from '../src/events'
import {
  addMarketplace,
  checkPlugins,
  type AgentOutside,
  followPlugins,
  type FoundPlugin,
  type HubAgent,
  type HubList,
  installPlugin,
  listHubPlugins,
  listOutside,
  listPluginJobs,
  type MarketplaceCheck,
  movePlugin,
  type PluginJob,
  type PluginsFollowed,
  refreshMarketplace,
  removeMarketplace,
  removePlugin,
  setProjectSwitch,
  settlePlugin,
  switchPlugin,
  updatePlugin,
} from '../src/plugins'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { answer, calls, error, lastSocket, later, useFakeCore } from './harness'

useFakeCore()

const LIST = 'GET /api/plugins/hub'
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
const listed = (over: Partial<HubList> = {}) => ({
  status: 200,
  body: { git: true, agents: [], marketplaces: [], plugins: [], jobs: [], ...over },
})
const jobsAre = (...jobs: PluginJob[]) => ({ status: 200, body: { jobs } })
const accepted = { status: 202, body: { job: 'J1' } }

const saved = { status: 200, body: { set: true, problems: ['tracked'] } }
const PROJECT = 'd:\\work\\a b&c\\.git'

const asked = () => calls.map((c) => `${c.method} ${c.path}`)

describe('calls', () => {
  it.each([
    ['local', ''],
    ['m 1', '/api/machines/m%201'],
  ])('go to machine %s', async (m, prefix) => {
    const other = m === 'local' ? TIMEOUT_MS : SLOW_TIMEOUT_MS
    const cases: [() => Promise<unknown>, string, string, unknown, number][] = [
      [() => listHubPlugins(m), 'GET', '/api/plugins/hub', undefined, other],
      [
        () => listOutside(m, 'a/b c'),
        'GET',
        '/api/plugins/outside/a%2Fb%20c',
        undefined,
        SLOW_TIMEOUT_MS,
      ],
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
      [
        () => movePlugin(m, 'M1', 'jira', ['A1'], PROJECT),
        'POST',
        '/api/plugins/move',
        { marketplace: 'M1', plugin: 'jira', agents: ['A1'], project: PROJECT },
        SLOW_TIMEOUT_MS,
      ],
      [
        () => listOutside(m, 'A1', PROJECT),
        'GET',
        '/api/plugins/outside/A1?project=d%3A%5Cwork%5Ca%20b%26c%5C.git',
        undefined,
        SLOW_TIMEOUT_MS,
      ],
      ...[true, false, null].map((on): (typeof cases)[number] => [
        () => setProjectSwitch(m, { project: PROJECT, kind: 'claude', plugin: 'a/b c' }, on),
        'PUT',
        '/api/plugins/project',
        { project: PROJECT, kind: 'claude', plugin: 'a/b c', on },
        SLOW_TIMEOUT_MS,
      ]),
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
              : path.endsWith('/project')
                ? saved
                : accepted
      answer(`${method} ${prefix}${path}`, reply)
      timer.mockClear()
      const got = await call()
      const sent = calls.at(-1)!
      expect(`${sent.method} ${sent.path}`).toBe(`${method} ${prefix}${path}`)
      expect(sent.body === undefined ? undefined : JSON.parse(sent.body)).toEqual(body)
      expect(timer.mock.calls[0]![1]).toBe(timeout)
      if (reply === accepted) expect(got).toBe('J1')
      if (reply === saved) expect(got).toEqual(saved.body)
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
      answer('GET /api/machines/m1/api/plugins/hub', listed())
      await follow('m1')
      changed(true)
      await flushPromises()
      expect(asked()).toEqual([])
      changed(true, 'm1')
      await flushPromises()
      expect(asked()).toEqual(['GET /api/machines/m1/api/plugins/hub'])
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
      answer('GET /api/machines/m1/api/plugins/hub', listed())
      await follow('m1')
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([])
      send('machine.resync', { id: 'm1' })
      await flushPromises()
      expect(asked()).toEqual(['GET /api/machines/m1/api/plugins/hub'])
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
    await followed.started('J1', 'install')
    expect(asked()).toEqual([JOBS])
    calls.length = 0
    await followed.started('J2', 'install')
    expect(asked()).toEqual([JOBS, LIST])
  })
})

describe('following the Hub and its agents', () => {
  const outsideOf = (id: string) => `GET /api/plugins/outside/${id}`
  const [A1, A2] = [outsideOf('A1'), outsideOf('A2')]
  let followed: PluginsFollowed
  let seq = 0

  const agent = (id: string, available = true): HubAgent => ({
    id,
    name: `agent-${id}`,
    kind: 'claude',
    kindName: 'Claude Code',
    available,
    reason: available ? null : 'CLI not found.',
  })
  const both = [agent('A1'), agent('A2')]
  const hub = (over: Partial<HubList> = {}) => ({
    status: 200,
    body: { git: true, agents: both, marketplaces: [], plugins: [], jobs: [], checks: [], ...over },
  })
  const found = (name: string): FoundPlugin => ({
    name,
    marketplace: 'team-tools',
    version: '1.0.0',
    enabled: true,
    kind: 'own',
    project: false,
    move: null,
    blocked: 'no_marketplace',
    extras: [],
  })
  const has = (...names: string[]): { status: number; body: AgentOutside } => ({
    status: 200,
    body: { error: null, plugins: names.map(found) },
  })
  const namesIn = (id: string) =>
    followed.state.outside.get(id)?.read?.plugins.map((plugin) => plugin.name) ?? null

  beforeEach(() => {
    seq = 0
    session.signedIn = true
    startEvents(0, 'R')
    lastSocket().serverOpen()
    answer(LIST, hub())
    answer(JOBS, jobsAre())
    answer(A1, has('one'))
    answer(A2, has('two'))
  })
  afterEach(() => {
    followed.stop()
    stopEvents()
  })

  async function send(type: string, data: unknown) {
    lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
    await flushPromises()
  }
  const changed = (done: boolean) => send('plugins.changed', { done })
  async function follow() {
    followed = followPlugins('local')
    await flushPromises()
  }

  it('asks each agent that is available once the list is there, all at once', async () => {
    const list = later()
    answer(LIST, list.reply)
    answer(A1, 'pending')
    await follow()
    expect(asked()).toEqual([LIST])
    list.give(hub({ agents: [...both, agent('A3', false)] }))
    await flushPromises()
    expect(asked()).toEqual([LIST, A1, A2])
    expect(followed.state.outside.get('A1')).toEqual({ isAsking: true, read: null, moved: [] })
    expect(namesIn('A2')).toEqual(['two'])
    expect(followed.state.outside.has('A3')).toBe(false)
  })

  it.each(['install', 'update', 'move', 'settle', 'remove'] as const)(
    'asks the agents again when a job is over: %s',
    async (kind) => {
      await follow()
      calls.length = 0
      answer(JOBS, jobsAre(job('J1', { kind })))
      await changed(false)
      expect(asked()).toEqual([JOBS])
      await changed(true)
      expect(asked()).toEqual([JOBS, LIST, A1, A2])
      // The core noticed something by itself, as when it asks an agent.
      await changed(true)
      expect(asked()).toEqual([JOBS, LIST, A1, A2, LIST])
    },
  )

  it('asks them again when one failed that nobody saw before, and only once', async () => {
    await follow()
    calls.length = 0
    const jobs = [job('J1', { state: 'failed', error: { code: 'AGENTS_FAILED', message: '' } })]
    answer(LIST, hub({ jobs }))
    await changed(true)
    await changed(true)
    expect(asked()).toEqual([LIST, A1, A2, LIST])
  })

  it.each(['turn_on', 'turn_off', 'refresh', 'add_marketplace'] as const)(
    'does not ask them after what cannot change theirs: %s',
    async (kind) => {
      await follow()
      calls.length = 0
      answer(JOBS, jobsAre(job('J1', { kind })), jobsAre())
      await changed(false)
      await changed(true)
      expect(asked()).toContain(LIST)
      expect(asked().filter((call) => call.includes('/outside/'))).toEqual([])
    },
  )

  it('asks them again after a gap', async () => {
    await follow()
    calls.length = 0
    await send('resync', {})
    expect(asked()).toEqual([LIST, A1, A2])
  })

  it('asks one agent alone', async () => {
    answer(A1, { status: 200, body: { error: 'It timed out.', plugins: [] } })
    await follow()
    expect(followed.state.outside.get('A1')!.read!.error).toBe('It timed out.')
    calls.length = 0
    answer(A1, has('one'))
    await followed.readOutside('A1')
    expect(asked()).toEqual([A1])
    expect(namesIn('A1')).toEqual(['one'])
  })

  it('keeps what an agent said until the new answer, and drops a late one', async () => {
    await follow()
    const [early, late] = [later(), later()]
    answer(A1, early.reply, late.reply)
    void followed.readOutside('A1')
    void followed.readOutside('A1')
    await flushPromises()
    expect(namesIn('A1')).toEqual(['one'])
    late.give(has('new'))
    await flushPromises()
    expect(namesIn('A1')).toEqual(['new'])
    early.give(has('old'))
    await flushPromises()
    expect(namesIn('A1')).toEqual(['new'])
    expect(followed.state.outside.get('A1')!.isAsking).toBe(false)
  })

  it('takes a request that failed for an agent that could not be read', async () => {
    answer(A1, 'network-error')
    answer(A2, error(500, 'INTERNAL', 'the core said'))
    await follow()
    const why = (id: string) => followed.state.outside.get(id)!.read
    expect(why('A1')).toEqual({ error: texts.unreachable, plugins: [] })
    expect(why('A2')).toEqual({ error: 'the core said', plugins: [] })
  })

  it('asks an agent that has become available, and forgets one that no longer is', async () => {
    answer(LIST, hub({ agents: [agent('A1'), agent('A2', false)] }))
    await follow()
    calls.length = 0
    answer(LIST, hub({ agents: [agent('A1', false), agent('A2')] }))
    await changed(true)
    expect(asked()).toEqual([LIST, A2])
    expect([...followed.state.outside.keys()]).toEqual(['A2'])
  })

  it('knows of a move that worked until the agent has said what it has now', async () => {
    await follow()
    answer(JOBS, jobsAre(job('J1', { kind: 'move' })), jobsAre())
    await changed(false)
    const slow = later()
    answer(A1, slow.reply)
    await changed(true)
    const moved = (id: string) => followed.state.outside.get(id)!.moved.map((one) => one.id)
    expect(followed.state.jobs).toEqual([])
    expect([moved('A1'), moved('A2')]).toEqual([['J1'], []])
    slow.give(has())
    await flushPromises()
    expect(moved('A1')).toEqual([])
  })

  describe('about one project', () => {
    const projects = ['p1', 'p2'].map((key) => ({ key, name: key, root: key, set: {}, problems: {} }))
    const of = (key: string) => `${A1}?project=${key}`
    const own = (name: string) => ({
      status: 200,
      body: { error: null, plugins: [found('one'), { ...found(name), project: true }] },
    })
    beforeEach(() => {
      answer(LIST, hub({ agents: [agent('A1')], projects }))
      answer(of('p1'), own('first'))
      answer(of('p2'), own('second'))
    })

    it("asks each agent again, and lets go of the other project's at once", async () => {
      await follow()
      calls.length = 0
      followed.choose('p1')
      followed.choose('p1')
      await flushPromises()
      expect(asked()).toEqual([of('p1')])
      expect(namesIn('A1')).toEqual(['one', 'first'])
      followed.choose('p2')
      expect(namesIn('A1')).toEqual(['one'])
      await flushPromises()
      expect(namesIn('A1')).toEqual(['one', 'second'])
      followed.choose(null)
      expect(namesIn('A1')).toEqual(['one'])
      await flushPromises()
      expect(asked()).toEqual([of('p1'), of('p2'), A1])
      expect(namesIn('A1')).toEqual(['one'])
    })

    it('drops what an agent said of the project before', async () => {
      await follow()
      const slow = later()
      answer(of('p1'), slow.reply)
      followed.choose('p1')
      followed.choose('p2')
      await flushPromises()
      slow.give(own('first'))
      await flushPromises()
      expect(namesIn('A1')).toEqual(['one', 'second'])
    })

    it('goes back to all of them when the project is gone', async () => {
      await follow()
      followed.choose('p1')
      await flushPromises()
      calls.length = 0
      answer(LIST, hub({ agents: [agent('A1')], projects: [projects[1]!] }))
      await changed(true)
      expect(followed.state.project).toBe(null)
      expect(asked()).toEqual([LIST, A1])
      expect(namesIn('A1')).toEqual(['one'])
    })

    it('finds out from an agent that the project is gone', async () => {
      await follow()
      calls.length = 0
      answer(of('p1'), error(404, 'NOT_FOUND', 'no such project'))
      answer(LIST, hub({ agents: [agent('A1')] }))
      followed.choose('p1')
      await flushPromises()
      expect(asked()).toEqual([of('p1'), LIST, A1])
      expect(followed.state.project).toBe(null)
      expect(followed.state.outside.get('A1')).toMatchObject({ isAsking: false, read: { error: null } })
    })

    it('says so when the project is still there all the same', async () => {
      await follow()
      calls.length = 0
      answer(of('p1'), error(404, 'NOT_FOUND', 'no such project'))
      followed.choose('p1')
      await flushPromises()
      expect(asked()).toEqual([of('p1'), LIST])
      expect(followed.state.outside.get('A1')!.read!.error).toBe('no such project')
    })
  })

  it('asks the agents after a job of its own that was over before anybody saw it', async () => {
    await follow()
    calls.length = 0
    await followed.started('J1', 'remove')
    expect(asked()).toEqual([JOBS, LIST, A1, A2])
    calls.length = 0
    await followed.started('J2', 'refresh')
    expect(asked()).toEqual([JOBS, LIST])
  })
})
