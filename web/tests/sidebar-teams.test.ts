import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { effectScope, type EffectScope } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import type { Ask, MachineView, Session, SessionFolder } from '../src/api'
import {
  buildMachines,
  keysStillThere,
  type Card,
  type Filter,
  type Prefs,
  type Project,
  type StatusGroup,
  type Tree,
} from '../src/components/sidebar/model'
import Sidebar from '../src/components/sidebar/Sidebar.vue'
import { makeRouter } from '../src/router'
import { startSessions } from '../src/sessions'
import { closeDialog } from '../src/ui'
import { startTabs } from '../src/workspace/tabs'
import { answer, calls, lastSocket, sessionOf, useFakeCore } from './harness'

useFakeCore()

const folderOf = (cwd: string): SessionFolder => ({
  key: cwd,
  kind: 'main',
  repo: { key: cwd, name: cwd.slice(1), root: cwd },
  subpath: null,
  branch: 'main',
  head: null,
  gitError: null,
  missing: false,
})
const inFolder = (id: string, cwd: string, over: Partial<Session> = {}) =>
  sessionOf(id, { cwd, folder: folderOf(cwd), state: 'running', ...over })
const under = (lead: string) => ({
  lead: { session: lead, hub: 'H1', title: 'Old title', machine: 'OLD-NAME' },
})
const ask = (to: Ask['to']): Ask => ({
  requestId: 'r1',
  to,
  by: null,
  note: null,
  request: { requestId: 'r1', kind: 'permission', title: 'git push', body: null, options: [] },
  outcome: null,
})
const WAITS_FOR_LEAD: Partial<Session> = { state: 'waiting', asks: [ask('lead')] }
const WAITS_FOR_USER: Partial<Session> = { state: 'waiting', asks: [ask('user')] }
const BACKGROUND: Partial<Session> = {
  background: [{ id: 'b1', kind: 'shell', description: '', startedAt: null }],
}

const P: Prefs = { groupBy: 'project', sortBy: 'added', collapsed: [], expanded: [] }
const S: Prefs = { ...P, groupBy: 'status' }
const ALL: Filter = { query: '' }

type Lists = Record<string, Session[] | null>
const build = (lists: Lists, prefs = P, filter = ALL) =>
  buildMachines(Object.keys(lists), (m) => lists[m] ?? null, null, prefs, filter, [])

function cardsOf(tree: Tree): Card[] {
  const groups = tree.groups.flatMap((g) =>
    'status' in g ? g.cards : (g.single ? [g.single] : g.workspaces).flatMap((w) => w.cards),
  )
  return [...(tree.pinned?.cards ?? []), ...groups]
}
const nested = (tree: Tree) =>
  cardsOf(tree).map((c) =>
    c.team === null
      ? c.session.id
      : { [c.session.id]: c.team.workers.map((w) => `${w.machine}/${w.session.id}`) },
  )

describe('teams in the model', () => {
  it('workers go under their lead, whatever their project and machine (V2)', () => {
    const [local, a] = build({
      local: [inFolder('L1', '/app'), inFolder('W1', '/tool', under('L1')), inFolder('N1', '/app')],
      a: [inFolder('W2', '/app', under('L1')), inFolder('N2', '/app')],
    })
    expect(nested(local!.tree)).toEqual(['N1', { L1: ['a/W2', 'local/W1'] }])
    expect((local!.tree.groups as Project[]).map((p) => [p.key, p.count])).toEqual([['pj:/app', 4]])
    expect(local!.count).toBe(4)
    expect(nested(a!.tree)).toEqual(['N2'])
    expect(a!.count).toBe(1)
    const workers = cardsOf(local!.tree)[1]!.team!.workers
    expect(workers.map((w) => [w.machine, w.showWhere, w.where])).toEqual([
      ['a', true, 'app · main'],
      ['local', true, 'tool · main'],
    ])
  })

  it('a worker in the folder of its lead does not repeat it', () => {
    const [local] = build({
      local: [inFolder('L1', '/app'), inFolder('W1', '/app', under('L1'))],
    })
    expect(cardsOf(local!.tree)[0]!.team!.workers[0]!.showWhere).toBe(false)
  })

  it('a worker whose lead is not in sight is listed where it is (V3)', () => {
    const worker = inFolder('W1', '/app', { ...under('L1'), ...WAITS_FOR_LEAD })
    expect(nested(build({ local: [worker] })[0]!.tree)).toEqual(['W1'])
    expect(nested(build({ local: [worker], a: null })[0]!.tree)).toEqual(['W1'])
    const byStatus = build({ local: [worker] }, S)[0]!.tree.groups as StatusGroup[]
    expect(byStatus.map((g) => [g.status, g.count])).toEqual([['working', 1]])
  })

  it('a worker of a worker is listed where it is (V4)', () => {
    const [local] = build({
      local: [
        inFolder('L1', '/app'),
        inFolder('W1', '/app', under('L1')),
        inFolder('W2', '/tool', under('W1')),
      ],
    })
    expect(nested(local!.tree)).toEqual(['W2', { L1: ['local/W1'] }])
    const chain = build({
      local: [inFolder('W1', '/app', under('gone')), inFolder('W2', '/tool', under('W1'))],
    })
    expect(nested(chain[0]!.tree)).toEqual(['W2', 'W1'])
  })

  it('only the lead places the team; the workers go in the same order (V5)', () => {
    const sessions = [
      inFolder('S1', '/app', { lastSentAt: 30 }),
      inFolder('S2', '/app', { lastSentAt: 20 }),
      inFolder('S3', '/app', { ...under('S2'), lastSentAt: 80 }),
      inFolder('S4', '/app', { ...under('S2'), lastSentAt: 90 }),
      inFolder('S5', '/app', { ...under('S2'), lastSentAt: 70 }),
    ]
    expect(nested(build({ local: sessions }, { ...P, sortBy: 'lastSent' })[0]!.tree)).toEqual([
      'S1',
      { S2: ['local/S4', 'local/S3', 'local/S5'] },
    ])
    expect(nested(build({ local: sessions })[0]!.tree)).toEqual([
      { S2: ['local/S5', 'local/S4', 'local/S3'] },
      'S1',
    ])
  })

  it('by status, a whole team goes into one group (V6)', () => {
    const groupFor = (lead: Partial<Session>, ...workers: Partial<Session>[]) => {
      const [local] = build(
        {
          local: [
            inFolder('L1', '/app', lead),
            ...workers.map((w, i) => inFolder(`W${i}`, '/app', { ...under('L1'), ...w })),
          ],
        },
        S,
      )
      const groups = local!.tree.groups as StatusGroup[]
      expect(groups).toHaveLength(1)
      expect(groups[0]!.count).toBe(1 + workers.length)
      return groups[0]!.status
    }
    const failed: Partial<Session> = { attention: 'failed' }
    const working: Partial<Session> = { turnRunning: true }
    const ended: Partial<Session> = { state: 'ended' }
    expect(groupFor(failed, working, WAITS_FOR_USER)).toBe('waiting')
    expect(groupFor(WAITS_FOR_USER, working)).toBe('waiting')
    expect(groupFor(failed, working)).toBe('failed')
    expect(groupFor({}, working)).toBe('working')
    expect(groupFor({ attention: 'done' }, { ...working, attention: 'done' })).toBe('working')
    expect(groupFor(ended, WAITS_FOR_LEAD)).toBe('working')
    expect(groupFor({}, failed, ended)).toBe('idle')
    expect(groupFor({ attention: 'done' }, {})).toBe('done')
    expect(groupFor({}, BACKGROUND)).toBe('idle')
    expect(groupFor(BACKGROUND, {})).toBe('background')
  })

  it('counts everyone, and who works (V9)', () => {
    const teamOf = (...workers: Partial<Session>[]) => {
      const [local] = build({
        local: [
          inFolder('L1', '/app', { turnRunning: true }),
          ...workers.map((w, i) => inFolder(`W${i}`, '/app', { ...under('L1'), ...w })),
        ],
      })
      return cardsOf(local!.tree)[0]!.team
    }
    expect(teamOf(BACKGROUND, { state: 'ended' })).toMatchObject({ count: 3, working: 2 })
    expect(teamOf(WAITS_FOR_LEAD, WAITS_FOR_USER, {})).toMatchObject({ count: 4, working: 1 })
    expect(teamOf({ turnRunning: true, attention: 'done' })).toMatchObject({ count: 2, working: 2 })
    expect(teamOf()).toBeNull()
  })

  it('a pinned lead takes its team along (V12)', () => {
    const [local] = build({
      local: [
        inFolder('L1', '/app', { pinnedAt: 5 }),
        inFolder('W1', '/app', under('L1')),
        inFolder('N1', '/app'),
      ],
      a: [inFolder('W2', '/app', { ...under('L1'), pinnedAt: 9 })],
    })
    expect(local!.tree.pinned!.cards.map((c) => c.session.id)).toEqual(['L1'])
    expect(local!.tree.pinned!.count).toBe(3)
    expect(nested(local!.tree)).toEqual([{ L1: ['a/W2', 'local/W1'] }, 'N1'])
  })

  it('a team folds by the key of its lead, open at first (V10)', () => {
    const lists = {
      local: [inFolder('L1', '/app'), inFolder('W1', '/app', under('L1'))],
      a: [inFolder('L2', '/app'), inFolder('W2', '/app', under('L2'))],
    }
    const teams = (collapsed: string[]) =>
      build(lists, { ...P, collapsed }).map(({ tree }) => {
        const { key, collapsed: folded } = cardsOf(tree)[0]!.team!
        return [key, folded]
      })
    expect(teams([])).toEqual([
      ['tm:L1', false],
      ['m:a:tm:L2', false],
    ])
    expect(teams(['m:a:tm:L2'])).toEqual([
      ['tm:L1', false],
      ['m:a:tm:L2', true],
    ])
    expect(build(lists)[0]!.tree.keysOf).toEqual({
      L1: ['pj:/app'],
      W1: ['pj:/app', 'tm:L1'],
    })
  })

  it('the key of a team goes only when the team is surely gone (V10)', () => {
    const lead = inFolder('L1', '/app')
    const worker = inFolder('W1', '/app', under('L1'))
    const kept = (sessions: Session[], a: Session[] | null, machinesKnown = true) =>
      keysStillThere(
        ['tm:L1'],
        [
          { machine: 'local', sessions, terminals: [] },
          { machine: 'a', sessions: a, terminals: [] },
        ],
        machinesKnown,
      ).has('tm:L1')
    expect(kept([lead, worker], [])).toBe(true)
    expect(kept([lead], [worker])).toBe(true)
    expect(kept([lead], null)).toBe(true)
    expect(kept([lead], [], false)).toBe(true)
    expect(kept([lead], [])).toBe(false)
    expect(kept([worker], null)).toBe(false)
  })

  it('a folded team shows its most urgent light on the lead (V11)', () => {
    const light = (collapsed: string[], ...workers: Partial<Session>[]) => {
      const [local] = build(
        {
          local: [
            inFolder('L1', '/app'),
            ...workers.map((w, i) => inFolder(`W${i}`, '/app', { ...under('L1'), ...w })),
          ],
        },
        { ...P, collapsed },
      )
      return cardsOf(local!.tree)[0]!.light
    }
    const failed: Partial<Session> = { attention: 'failed' }
    const folded = ['tm:L1']
    expect(light(folded, failed, WAITS_FOR_USER)).toBe('waiting')
    expect(light(folded, failed, WAITS_FOR_LEAD)).toBe('failed')
    expect(light(folded, { turnRunning: true }, WAITS_FOR_LEAD)).toBe('working')
    expect(light(folded, BACKGROUND, WAITS_FOR_LEAD)).toBe('waitingLead')
    expect(light(folded, { state: 'ended' })).toBe('idle')
    expect(light([], failed, WAITS_FOR_USER)).toBe('idle')
  })

  it('a folded project lights up for a worker inside (V11)', () => {
    const [local] = build(
      { local: [inFolder('L1', '/app')], a: [inFolder('W1', '/x', { ...under('L1'), ...WAITS_FOR_LEAD })] },
      { ...P, collapsed: ['pj:/app'] },
    )
    expect((local!.tree.groups as Project[])[0]).toMatchObject({ count: 2, worst: 'waitingLead' })
    expect(local!.worst).toBe('waitingLead')
  })

  it('a search finds a worker with its lead, or the lead alone (V13)', () => {
    const lists = {
      local: [
        inFolder('L1', '/app', { title: 'Ship it' }),
        inFolder('W1', '/app', { ...under('L1'), title: 'Fix tests', ...WAITS_FOR_USER }),
        inFolder('N1', '/app', { title: 'Other' }),
      ],
      a: [inFolder('W2', '/tool', { ...under('L1'), title: 'Write docs' })],
    }
    for (const prefs of [P, S]) {
      const search = (query: string) => {
        const [local] = build(lists, { ...prefs, collapsed: ['tm:L1'] }, { query })
        return local!
      }
      expect(nested(search('docs').tree)).toEqual([{ L1: ['a/W2'] }])
      expect(search('docs').count).toBe(2)
      expect(cardsOf(search('docs').tree)[0]!.team).toMatchObject({ collapsed: false, count: 3 })
      expect(nested(search('ship').tree)).toEqual([{ L1: [] }])
      expect(cardsOf(search('ship').tree)[0]!.light).toBe('idle')
      expect(nested(search('nothing').tree)).toEqual([])
      expect(cardsOf(search('').tree).find((c) => c.team)!.team!.collapsed).toBe(true)
    }
    const [local] = build(lists, S, { query: 'docs' })
    expect((local!.tree.groups as StatusGroup[]).map((g) => g.status)).toEqual(['waiting'])
  })
})

describe('teams in the sidebar', () => {
  let w: VueWrapper
  let router: Router
  let tabs: EffectScope | undefined
  let seq = 1

  beforeEach(() => {
    localStorage.removeItem('alweice-hub-sidebar-view')
    localStorage.removeItem('alweice-hub-sidebar-machines')
    closeDialog()
    seq = 1
  })
  afterEach(() => {
    w?.unmount()
    tabs?.stop()
  })

  const box = (over: Partial<MachineView> = {}): MachineView => ({
    id: 'a',
    name: 'dev-box',
    target: 'wc@a',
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

  async function show(
    lists: { local: Session[]; a?: Session[] },
    { path = '/', machine = box() }: { path?: string; machine?: MachineView } = {},
  ) {
    const machines = lists.a ? [machine] : []
    const listed = (sessions: Session[], over = {}) => ({
      status: 200,
      body: { sessions, seq: 1, run: 'RM', ...over },
    })
    answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
    answer('GET /api/sessions', listed(lists.local))
    if (lists.a) {
      const offline = machine.state === 'offline'
      answer('GET /api/machines/a/api/sessions', listed(lists.a, { offline }))
      answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
    }
    await startSessions()
    lastSocket().serverOpen()
    lastSocket().serverSend({
      machine: 'local',
      seq: 0,
      type: 'hello',
      session: null,
      data: { run: 'RM', machines: Object.fromEntries(machines.map((m) => [m.id, 'RM'])) },
    })
    await mountAt(path)
  }

  async function mountAt(path: string) {
    router = makeRouter(createMemoryHistory())
    await router.push(path)
    tabs?.stop()
    tabs = effectScope()
    tabs.run(() => startTabs(router))
    w = mount(Sidebar, {
      props: { width: 280 },
      global: { plugins: [router] },
      attachTo: document.body,
    })
    await settle()
  }

  async function settle() {
    for (let i = 0; i < 4; i++) {
      await flushPromises()
      await router.isReady()
    }
  }

  async function patch(id: string, data: Partial<Session>, machine = 'local') {
    lastSocket().serverSend({ machine, seq: ++seq, type: 'session.patch', session: id, data })
    await settle()
  }

  const itemOf = (id: string) =>
    w.findAll('li').find((li) => li.find(`:scope > a[href$="/sessions/${id}"]`).exists())!
  const hrefs = (at: string) => w.findAll(`${at} [data-test=session]`).map((c) => c.attributes('href'))
  const summaryOf = (id: string) => itemOf(id).get('[data-test=team-summary]').text()

  it('a worker of another machine is under its lead with the machine named (V2)', async () => {
    await show({
      local: [inFolder('L1', '/app'), inFolder('W1', '/app', under('L1'))],
      a: [inFolder('W2', '/tool', under('L1'))],
    })
    expect(hrefs('[data-machine=local]')).toEqual([
      '/sessions/L1',
      '/m/a/sessions/W2',
      '/sessions/W1',
    ])
    expect(hrefs('[data-machine=a]')).toEqual([])
    expect(hrefs('[data-test=team-workers]')).toEqual(['/m/a/sessions/W2', '/sessions/W1'])
    expect(itemOf('W2').get('[data-test=session-machine]').text()).toBe('dev-box')
    expect(itemOf('W1').find('[data-test=session-machine]').exists()).toBe(false)

    answer('DELETE /api/machines/a/api/sessions/W2', { status: 204 })
    await itemOf('W2').get('[data-test=delete-session]').trigger('click')
    await w.get('[data-test=confirm-remove-session]').trigger('click')
    await settle()
    expect(calls.filter((c) => c.method === 'DELETE').map((c) => c.path)).toEqual([
      '/api/machines/a/api/sessions/W2',
    ])
    expect(hrefs('[data-test=team-workers]')).toEqual(['/sessions/W1'])
  })

  it('a worker of this computer under a lead elsewhere names this computer', async () => {
    await show({ local: [inFolder('W1', '/app', under('L1'))], a: [inFolder('L1', '/app')] })
    expect(hrefs('[data-machine=a]')).toEqual(['/m/a/sessions/L1', '/sessions/W1'])
    expect(itemOf('W1').get('[data-test=session-machine]').text()).toBe('This computer')
  })

  it('only the workers of an offline machine are greyed', async () => {
    await show(
      {
        local: [inFolder('L1', '/app'), inFolder('W1', '/app', under('L1'))],
        a: [inFolder('W2', '/app', under('L1'))],
      },
      { machine: box({ state: 'offline', reason: 'unreachable' }) },
    )
    expect(itemOf('W2').attributes('data-offline')).toBe('true')
    expect(itemOf('L1').attributes('data-offline')).toBeUndefined()
    expect(itemOf('W1').attributes('data-offline')).toBeUndefined()
  })

  it('the row of the lead says how many there are and work (V9)', async () => {
    await show({
      local: [
        inFolder('L1', '/app', { turnRunning: true }),
        inFolder('W1', '/app', { ...under('L1'), ...BACKGROUND }),
        inFolder('W2', '/app', { ...under('L1'), state: 'ended' }),
        inFolder('N1', '/app'),
      ],
    })
    expect(summaryOf('L1')).toBe('3 sessions · 2 working')
    await patch('W1', { background: [] })
    expect(summaryOf('L1')).toBe('3 sessions · 1 working')
    await patch('L1', { turnRunning: false })
    expect(summaryOf('L1')).toBe('3 sessions')
    expect(itemOf('N1').find('[data-test=team-summary]').exists()).toBe(false)
  })

  it('only the lead has a pin (V12)', async () => {
    await show({
      local: [inFolder('L1', '/app', { pinnedAt: 5 }), inFolder('W1', '/app', under('L1'))],
    })
    expect(hrefs('[data-test=pinned]')).toEqual(['/sessions/L1', '/sessions/W1'])
    expect(w.find('[data-test=project]').exists()).toBe(false)
    expect(itemOf('L1').find('[data-test=pin-session]').exists()).toBe(true)
    expect(itemOf('W1').find('[data-test=pin-session]').exists()).toBe(false)
    expect(itemOf('W1').find('[data-test=rename-session]').exists()).toBe(true)
  })

  it('a patch moves a session under another lead at once (V15)', async () => {
    await show({
      local: [inFolder('L2', '/app'), inFolder('L1', '/app'), inFolder('W1', '/tool')],
    })
    expect(w.find('[data-test=team-workers]').exists()).toBe(false)
    await patch('W1', under('L1'))
    expect(itemOf('L1').element.nextElementSibling!.contains(itemOf('W1').element)).toBe(true)
    await patch('W1', under('L2'))
    expect(itemOf('L2').element.nextElementSibling!.contains(itemOf('W1').element)).toBe(true)
    expect(itemOf('L1').find('[data-test=team-summary]').exists()).toBe(false)
    await patch('W1', { lead: null })
    expect(w.find('[data-test=team-workers]').exists()).toBe(false)
    expect(hrefs('[data-test=project]')).toEqual([
      '/sessions/W1',
      '/sessions/L2',
      '/sessions/L1',
    ])
  })

  const toggleOf = (id: string) => itemOf(id).get('[data-test=team-toggle]')
  const lightOf = (id: string) => itemOf(id).get('a .mark').attributes('aria-label')
  const saved = () =>
    (JSON.parse(localStorage.getItem('alweice-hub-sidebar-view') ?? '{}') as Partial<Prefs>)
      .collapsed ?? []

  it('a team folds, lights its lead and stays folded on reload (V10, V11)', async () => {
    await show({
      local: [inFolder('L1', '/app')],
      a: [inFolder('W1', '/app', { ...under('L1'), ...WAITS_FOR_LEAD })],
    })
    expect(toggleOf('L1').attributes('aria-expanded')).toBe('true')
    expect(lightOf('L1')).toBe('Idle')
    expect(lightOf('W1')).toBe('Waiting for lead')

    await toggleOf('L1').trigger('click')
    expect(saved()).toEqual(['tm:L1'])
    expect(toggleOf('L1').attributes('aria-expanded')).toBe('false')
    expect(w.find('[data-test=team-workers]').exists()).toBe(false)
    expect(lightOf('L1')).toBe('Waiting for lead')
    expect(summaryOf('L1')).toBe('2 sessions')
    await patch('W1', { state: 'running', asks: [], attention: 'failed' }, 'a')
    expect(lightOf('L1')).toBe('Failed')

    w.unmount()
    await mountAt('/')
    expect(toggleOf('L1').attributes('aria-expanded')).toBe('false')
    await toggleOf('L1').trigger('click')
    expect(saved()).toEqual([])
    expect(lightOf('L1')).toBe('Idle')

    await toggleOf('L1').trigger('click')
    await patch('W1', { lead: null }, 'a')
    expect(saved()).toEqual([])
  })

  it('a search opens a folded team, and leaves it folded after (V13)', async () => {
    localStorage.setItem('alweice-hub-sidebar-view', JSON.stringify({ ...P, collapsed: ['tm:L1'] }))
    await show({
      local: [
        inFolder('L1', '/app', { title: 'Ship it' }),
        inFolder('W1', '/app', { ...under('L1'), title: 'Fix tests' }),
        inFolder('W2', '/app', { ...under('L1'), title: 'Write docs' }),
      ],
    })
    expect(hrefs('aside')).toEqual(['/sessions/L1'])
    await w.get('[data-test=search]').setValue('docs')
    expect(hrefs('aside')).toEqual(['/sessions/L1', '/sessions/W2'])
    expect(toggleOf('L1').attributes('disabled')).toBeDefined()
    await w.get('[data-test=search]').setValue('ship')
    expect(hrefs('aside')).toEqual(['/sessions/L1'])
    await w.get('[data-test=clear-search]').trigger('click')
    expect(hrefs('aside')).toEqual(['/sessions/L1'])
    expect(toggleOf('L1').attributes('aria-expanded')).toBe('false')
    expect(saved()).toEqual(['tm:L1'])
  })

  const selectedHrefs = () => w.findAll('[aria-current=page]').map((c) => c.attributes('href'))

  it('opening a worker by its address opens what it is folded in (V14)', async () => {
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      JSON.stringify({ ...P, collapsed: ['tm:L1', 'pj:/app', 'pj:/tool'] }),
    )
    localStorage.setItem('alweice-hub-sidebar-machines', '["local","a"]')
    await show(
      {
        local: [inFolder('L1', '/app'), inFolder('N1', '/tool')],
        a: [inFolder('W1', '/app', under('L1'))],
      },
      { path: '/m/a/sessions/W1' },
    )
    expect(saved()).toEqual(['pj:/tool'])
    expect(localStorage.getItem('alweice-hub-sidebar-machines')).toBe('["a"]')
    expect(selectedHrefs()).toEqual(['/m/a/sessions/W1'])
  })

  it('the selected session moved into a folded team stays selected and in sight (V14)', async () => {
    await show(
      {
        local: [
          inFolder('L1', '/app'),
          inFolder('W1', '/app', under('L1')),
          inFolder('N1', '/tool'),
        ],
      },
      { path: '/sessions/N1' },
    )
    await toggleOf('L1').trigger('click')
    expect(saved()).toEqual(['tm:L1'])
    const scroller = w.get('.scroll-thin').element
    scroller.scrollTop = 40

    await patch('N1', under('L1'))
    expect(saved()).toEqual([])
    expect(selectedHrefs()).toEqual(['/sessions/N1'])
    expect(router.currentRoute.value.path).toBe('/sessions/N1')
    expect(scroller.scrollTop).toBe(40)

    await toggleOf('L1').trigger('click')
    expect(saved()).toEqual(['tm:L1'])
    await patch('W1', { turnRunning: true })
    expect(saved()).toEqual(['tm:L1'])
  })

  it('a folded team with the selected session stays folded in another group (V14)', async () => {
    localStorage.setItem('alweice-hub-sidebar-view', JSON.stringify({ ...S, collapsed: ['st:idle'] }))
    await show(
      { local: [inFolder('L1', '/app'), inFolder('W1', '/app', { ...under('L1'), turnRunning: true })] },
      { path: '/sessions/W1' },
    )
    await toggleOf('L1').trigger('click')
    expect(saved()).toEqual(['st:idle', 'tm:L1'])

    await patch('W1', { turnRunning: false })
    expect(w.get('[data-test=status-group]').attributes('data-status')).toBe('idle')
    expect(hrefs('aside')).toEqual(['/sessions/L1'])
    expect(saved()).toEqual(['tm:L1'])
  })

  it('moved under a lead of the same folded project, the selected session is in sight (V14)', async () => {
    await show(
      {
        local: [
          inFolder('L1', '/app'),
          inFolder('W1', '/app', under('L1')),
          inFolder('N1', '/app'),
        ],
      },
      { path: '/sessions/N1' },
    )
    await toggleOf('L1').trigger('click')
    await w.get('[data-test=project-toggle]').trigger('click')
    expect(saved()).toEqual(['tm:L1', 'pj:/app'])
    await patch('N1', under('L1'))
    expect(saved()).toEqual([])
    expect(selectedHrefs()).toEqual(['/sessions/N1'])
  })
})
