// The agents' quota: the snapshot and agent.quota, the first connection's since, the order of
// the rows, what a window shows at a given time and whether the panel is open.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import {
  getAgentAccount,
  type Agent,
  type AgentQuota,
  type MachineView,
  type QuotaWindow,
  type Session,
} from '../src/api'
import { session } from '../src/session'
import { resetSessions, sessionsState, startSessions } from '../src/sessions'
import {
  askEmails,
  formatClock,
  formatCountdown,
  keepMachines,
  keepQuotasOf,
  loadQuotas,
  readPanelExpanded,
  resetUsage,
  savePanelExpanded,
  usageBlocks,
  usageRows,
  usageState,
  windowView,
  type UsageBlock,
  type UsageData,
  type UsageMachine,
  type UsageMachineState,
  type UsageRow,
} from '../src/usage'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  sessionOf,
  settle,
  sockets,
  state,
  useFakeCore,
  type Reply,
} from './harness'

useFakeCore()

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const url = (since: number, run: string) =>
  `ws://${location.host}/api/events?since=${since}&run=${run}&m=`

const quotaOf = (agentId: string, usedBp: number, seqTag = ''): AgentQuota => ({
  agentId,
  quota: {
    groups: [
      {
        id: `main${seqTag}`,
        label: null,
        title: null,
        windows: [{ id: '5h', label: '5h', usedBp, resetsAt: 1796979600 }],
      },
    ],
  },
  updatedAt: 1796968000,
  error: null,
})
const quotaEvent = (seq: number, data: AgentQuota) => ({
  machine: 'local',
  seq,
  type: 'agent.quota',
  session: null,
  data,
})
const quotaCalls = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/quotas').length

/** Signs in and loads, with the quota snapshot given. */
async function loaded(snapshot: { seq: number; quotas: AgentQuota[] }) {
  session.phase = 'ready'
  session.signedIn = true
  answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: snapshot.seq, run: 'R' } })
  answer('GET /api/quotas', { status: 200, body: snapshot })
  await startSessions()
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
}

describe('usage data', () => {
  it('first connection starts from the older snapshot', async () => {
    const Y = quotaOf('A1', 1000)
    const X = quotaOf('A1', 2000)
    const quotas = later()
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 20, run: 'R' },
    })
    answer('GET /api/quotas', quotas.reply)
    await open('/agents')
    // The list is back, the quota is not: no connection yet.
    expect(sessionsState.sessions).toHaveLength(1)
    expect(sockets).toHaveLength(0)
    quotas.give({ status: 200, body: { seq: 15, quotas: [Y] } })
    await settle()
    expect(sockets.map((s) => s.url)).toEqual([url(15, 'R')])
    expect(usageState.quotas.local?.A1).toEqual(Y)

    // Newer than the quota: kept. Not newer than the list: dropped, as before.
    lastSocket().serverOpen()
    lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    lastSocket().serverSend(quotaEvent(17, X))
    lastSocket().serverSend({
      machine: 'local',
      seq: 18,
      type: 'session.updated',
      session: 'S1',
      data: sessionOf('S1', { title: 'Changed' }),
    })
    await settle()
    expect(usageState.quotas.local?.A1).toEqual(X)
    expect(sessionsState.sessions![0]!.title).toBe('Title S1')
  })

  it('first connection without a quota snapshot starts from the list', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 20, run: 'R' },
    })
    answer('GET /api/quotas', error(500, 'internal', 'boom'))
    await open('/agents')
    expect(sockets.map((s) => s.url)).toEqual([url(20, 'R')])
  })

  it('quota snapshot and events', async () => {
    const first = quotaOf('A1', 1000)
    await loaded({ seq: 10, quotas: [first] })
    expect(usageState.quotas.local?.A1).toEqual(first)
    expect(usageState.kinds).toEqual(['claude', 'agy'])

    // No newer than the snapshot: dropped.
    lastSocket().serverSend(quotaEvent(9, quotaOf('A1', 3000)))
    expect(usageState.quotas.local?.A1).toEqual(first)
    // Newer: replaces it.
    const next = quotaOf('A1', 4000)
    lastSocket().serverSend(quotaEvent(11, next))
    expect(usageState.quotas.local?.A1).toEqual(next)
    // Another event of no session changes nothing.
    lastSocket().serverSend({
      machine: 'local',
      seq: 12,
      type: 'agent.other',
      session: null,
      data: quotaOf('A1', 5000),
    })
    expect(usageState.quotas.local?.A1).toEqual(next)
    // A machine not on the list: dropped, also with a newer seq.
    lastSocket().serverSend({ ...quotaEvent(50, quotaOf('A1', 6000)), machine: 'a' })
    expect(usageState.quotas.local?.A1).toEqual(next)

    // A resync reads the snapshot again.
    const before = quotaCalls()
    lastSocket().serverSend({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    await flushPromises()
    expect(quotaCalls()).toBe(before + 1)

    // Signing out forgets it.
    resetSessions()
    expect(usageState.quotas).toEqual({})
  })

  it('events while the snapshot loads', async () => {
    await loaded({ seq: 5, quotas: [] })
    const X = quotaOf('A1', 2000)
    const Y = quotaOf('A1', 1000)

    // The snapshot is older than the event: the event wins.
    let snapshot = later()
    answer('GET /api/quotas', snapshot.reply)
    let loading = loadQuotas()
    lastSocket().serverSend(quotaEvent(12, X))
    snapshot.give({ status: 200, body: { seq: 11, quotas: [Y] } })
    expect(await loading).toBe(11)
    expect(usageState.quotas.local?.A1).toEqual(X)

    // The snapshot is newer than the event: the snapshot wins.
    snapshot = later()
    answer('GET /api/quotas', snapshot.reply)
    loading = loadQuotas()
    lastSocket().serverSend(quotaEvent(12, X))
    snapshot.give({ status: 200, body: { seq: 13, quotas: [Y] } })
    expect(await loading).toBe(13)
    expect(usageState.quotas.local?.A1).toEqual(Y)
  })

  it('usage rows follow the list', () => {
    const agent = (id: string, kind: string, name: string) => ({ id, kind, name }) as Agent
    const agents = [agent('A3', 'claude', 'alpha'), agent('A2', 'other', 'job'), agent('A1', 'claude', 'work')]
    const kinds = ['claude', 'other']
    const of = (id: string, agentId: string, agentName: string): Session =>
      sessionOf(id, { agentId, agentName })
    const ids = (sessions: Session[] | null, known: Agent[] | null = agents, k = kinds) =>
      usageRows(sessions, known, k).map((r) => r.agentId)

    const list = [of('S5', 'A2', 'job'), of('S4', 'A1', 'work'), of('S3', 'A3', 'alpha'), of('S2', 'A1', 'work')]
    expect(ids(list)).toEqual(['A3', 'A1', 'A2'])
    expect(usageRows(list, agents, kinds).map((r) => r.name)).toEqual(['alpha', 'work', 'job'])
    expect(ids(null)).toEqual([])
    expect(ids([])).toEqual([])

    // Not among the agents: the conversation's name, after every known one.
    const gone = [...list, of('S6', 'A9', 'Zed'), of('S7', 'A8', 'beta')]
    expect(ids(gone)).toEqual(['A3', 'A1', 'A2', 'A8', 'A9'])
    expect(usageRows(gone, agents, kinds).at(-1)!.name).toBe('Zed')
    // A kind not in kinds: after every known kind.
    expect(ids(list, agents, ['other'])).toEqual(['A2', 'A3', 'A1'])
    // Adding or removing a conversation keeps the others in place.
    expect(ids([of('S9', 'A1', 'work'), ...list])).toEqual(['A3', 'A1', 'A2'])
    expect(ids(list.filter((s) => s.agentId !== 'A1'))).toEqual(['A3', 'A2'])
  })

  it('window view', () => {
    const now = 1796968800 * 1000 // 2026-12-11T06:00:00Z
    const w = (over: Partial<QuotaWindow> = {}): QuotaWindow => ({
      id: '5h',
      label: '5h',
      usedBp: 2010,
      resetsAt: 1796979600,
      ...over,
    })
    expect(windowView(w(), now)).toEqual({
      id: '5h',
      label: '5h',
      bp: 2010,
      percent: '20%',
      level: 'normal',
      countdown: '3h 0m',
      time: formatClock(1796979600),
    })
    expect(windowView(w({ usedBp: 8680 }), now).level).toBe('caution')
    expect(windowView(w({ resetsAt: null }), now)).toMatchObject({ countdown: '—', time: null })

    // The reset has come, or had come already: nothing used, no countdown.
    for (const resetsAt of [1796968800, 1796968000]) {
      expect(windowView(w({ usedBp: 9800, resetsAt }), now)).toMatchObject({
        bp: 0,
        percent: '0%',
        level: 'normal',
        countdown: '—',
        time: null,
      })
    }

    const countdowns: [number, string][] = [
      [59_999, '<1m'],
      [60_000, '1m'],
      [3_120_000, '52m'],
      [3_599_999, '59m'],
      [3_600_000, '1h 0m'],
      [6_720_000, '1h 52m'],
      [86_340_000, '23h 59m'],
      [86_400_000, '1d 0h'],
      [417_600_000, '4d 20h'],
    ]
    for (const [ms, shown] of countdowns) expect(formatCountdown(ms), String(ms)).toBe(shown)

    // The browser's time zone, whatever it is here.
    const d = new Date(1796979600 * 1000)
    const two = (n: number) => String(n).padStart(2, '0')
    expect(formatClock(1796979600)).toBe(
      `${d.getMonth() + 1}/${d.getDate()} ${two(d.getHours())}:${two(d.getMinutes())}`,
    )
    expect(formatClock(1796979600)).toMatch(/^\d{1,2}\/\d{1,2} \d{2}:\d{2}$/)
    // At UTC+0 that is 12/11 09:00; elsewhere it differs by the offset.
    if (d.getTimezoneOffset() === 0) expect(formatClock(1796979600)).toBe('12/11 09:00')
  })

  it('the panel remembers whether it is open', () => {
    const KEY = 'alweice-hub-usage-panel'
    expect(readPanelExpanded()).toBe(false)
    localStorage.setItem(KEY, '{"expanded":true}')
    expect(readPanelExpanded()).toBe(true)
    localStorage.setItem(KEY, '{"expanded":false}')
    expect(readPanelExpanded()).toBe(false)
    for (const broken of ['not json', 'null', 'true', '[]', '{}', '{"expanded":"yes"}', '{"expanded":1}']) {
      localStorage.setItem(KEY, broken)
      expect(readPanelExpanded(), broken).toBe(false)
    }

    savePanelExpanded(true)
    expect(localStorage.getItem(KEY)).toBe('{"expanded":true}')
    savePanelExpanded(false)
    expect(localStorage.getItem(KEY)).toBe('{"expanded":false}')

    localStorage.setItem(KEY, '{"expanded":true}')
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked')
    })
    expect(readPanelExpanded()).toBe(false)
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('quota')
    })
    expect(() => savePanelExpanded(true)).not.toThrow()
    vi.restoreAllMocks()
  })
})

const mail = (email: string | null) => ({ status: 200, body: { email } })

describe('account e-mails', () => {
  const accountCalls = () => calls.filter((c) => c.path.endsWith('/account')).map((c) => c.path)

  it('account e-mails are asked once', async () => {
    answer('GET /api/agents/A1/account', mail('a@example.com'))
    answer('GET /api/agents/A2/account', mail(null))
    answer('GET /api/agents/A%2F1%20x/account', mail('x@example.com'))
    expect(await getAgentAccount('A1')).toBe('a@example.com')
    expect(await getAgentAccount('A2')).toBeNull()
    expect(await getAgentAccount('A/1 x')).toBe('x@example.com')
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
      'GET /api/agents/A1/account',
      'GET /api/agents/A2/account',
      'GET /api/agents/A%2F1%20x/account',
    ])
    calls.length = 0

    const a1 = later()
    answer('GET /api/agents/A1/account', a1.reply)
    const first = askEmails('local', ['A1', 'A1', 'A2'])
    const second = askEmails('local', ['A1'])
    await flushPromises()
    expect(accountCalls()).toEqual(['/api/agents/A1/account', '/api/agents/A2/account'])
    a1.give(mail('a@example.com'))
    await Promise.all([first, second])
    expect(usageState.emails).toEqual({ local: { A1: 'a@example.com', A2: null } })
    await askEmails('local', ['A1', 'A2'])
    expect(accountCalls()).toHaveLength(2)
  })

  it('account e-mail failures are null', async () => {
    session.phase = 'ready'
    answer('GET /api/agents/A1/account', error(500, 'INTERNAL', 'Internal error.'))
    answer('GET /api/agents/A2/account', error(404, 'NOT_FOUND', 'Agent not found.'))
    answer('GET /api/agents/A3/account', 'network-error')
    await askEmails('local', ['A1', 'A2', 'A3'])
    expect(usageState.emails).toEqual({ local: { A1: null, A2: null, A3: null } })
    expect(session.phase).not.toBe('unreachable')
  })

  it('signing out drops e-mails', async () => {
    const a1 = later()
    answer('GET /api/agents/A1/account', a1.reply, mail('b@example.com'))
    const asked = askEmails('local', ['A1'])
    await flushPromises()
    resetUsage()
    a1.give(mail('a@example.com'))
    await asked
    expect(usageState.emails).toEqual({})
    await askEmails('local', ['A1'])
    expect(accountCalls()).toEqual(['/api/agents/A1/account', '/api/agents/A1/account'])
    expect(usageState.emails).toEqual({ local: { A1: 'b@example.com' } })
  })

  it('a quota reload keeps the e-mail answer', async () => {
    const a1 = later()
    answer('GET /api/agents/A1/account', a1.reply)
    const asked = askEmails('local', ['A1'])
    await flushPromises()
    await loadQuotas()
    a1.give(mail('a@example.com'))
    await asked
    expect(usageState.emails).toEqual({ local: { A1: 'a@example.com' } })
  })
})

describe('usage of every machine (PRD-34)', () => {
  const ok = (body: unknown) => ({ status: 200, body })
  const machine = (id: string, name: string, over: Partial<MachineView> = {}): MachineView => ({
    id,
    name,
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
  const A = machine('a', 'dev-box')
  const B = machine('b', 'gpu', { state: 'offline' })
  const quotaPaths = () =>
    calls.filter((c) => c.method === 'GET' && c.path.endsWith('/api/quotas')).map((c) => c.path)
  const remoteQuotaCalls = (m: string) =>
    quotaPaths().filter((p) => p === `/api/machines/${m}/api/quotas`).length
  const quotaOn = (m: string, seq: number, data: AgentQuota) => ({ ...quotaEvent(seq, data), machine: m })
  const machineEvent = (type: string, data: object) => ({
    machine: 'local',
    seq: ++eventSeq,
    type,
    session: null,
    data,
  })
  let eventSeq = 100
  const stateOf = (x: MachineView) => {
    const { id, name: _name, target: _target, os: _os, ...rest } = x
    return { id, ...rest }
  }

  /** Signs in with machines `machines`, each one's list and quota as given, and connects. */
  async function signedIn(
    machines: MachineView[],
    {
      local = { seq: 3, quotas: [] as AgentQuota[] },
      remote = {} as Record<string, Reply>,
      lists = {} as Record<string, Reply>,
    } = {},
  ) {
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/sessions', ok({ sessions: [], seq: local.seq, run: 'R' }))
    answer('GET /api/quotas', ok(local))
    answer('GET /api/machines', ok({ machines, configHosts: [] }))
    for (const m of machines) {
      answer(
        `GET /api/machines/${m.id}/api/sessions`,
        lists[m.id] ?? ok({ sessions: [], seq: 0, run: `R-${m.id}` }),
      )
      answer(`GET /api/machines/${m.id}/api/agents`, ok({ agents: [] }))
      answer(
        `GET /api/machines/${m.id}/api/quotas`,
        remote[m.id] ?? ok({ seq: 0, quotas: [] }),
      )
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
    await flushPromises()
  }

  it('each machine connected and compatible is read on its own (V1)', async () => {
    const mine = quotaOf('A1', 1000)
    const theirs = quotaOf('A1', 2000)
    await signedIn([A, B], {
      local: { seq: 3, quotas: [mine] },
      remote: { a: ok({ seq: 7, quotas: [theirs] }) },
    })
    expect(quotaPaths()).toEqual(['/api/quotas', '/api/machines/a/api/quotas'])
    expect(usageState.quotas.local).toEqual({ A1: mine })
    expect(usageState.quotas.a).toEqual({ A1: theirs })
    expect(usageState.quotas.b).toBeUndefined()
    // The kinds are this machine's only.
    expect(calls.filter((c) => c.path.endsWith('/agent-kinds')).map((c) => c.path)).toEqual([
      '/api/agent-kinds',
    ])
  })

  it("each machine's events are compared with its own snapshot (V2)", async () => {
    const theirs = quotaOf('R1', 2000)
    await signedIn([A], { remote: { a: ok({ seq: 7, quotas: [theirs] }) } })
    lastSocket().serverSend(quotaOn('a', 6, quotaOf('R1', 3000)))
    expect(usageState.quotas.a).toEqual({ R1: theirs })
    const next = quotaOf('R1', 4000)
    lastSocket().serverSend(quotaOn('a', 8, next))
    expect(usageState.quotas.a).toEqual({ R1: next })
    // This machine's snapshot is at 3: its 6 is newer, whatever a's count says.
    const mine = quotaOf('A1', 5000)
    lastSocket().serverSend(quotaEvent(6, mine))
    expect(usageState.quotas.local).toEqual({ A1: mine })
    expect(usageState.quotas.a).toEqual({ R1: next })
    // A machine not on the list: dropped.
    lastSocket().serverSend(quotaOn('z', 50, quotaOf('Z1', 100)))
    expect(usageState.quotas.z).toBeUndefined()
  })

  it("events while a machine's snapshot loads (V3)", async () => {
    await signedIn([A], { remote: { a: ok({ seq: 5, quotas: [] }) } })
    const X = quotaOf('R1', 2000)
    const Y = quotaOf('R1', 1000)

    // The snapshot is older than the event: the event wins.
    let snapshot = later()
    answer('GET /api/machines/a/api/quotas', snapshot.reply)
    let loading = loadQuotas('a')
    lastSocket().serverSend(quotaOn('a', 12, X))
    expect(usageState.quotas.a).toEqual({ R1: X })
    snapshot.give(ok({ seq: 11, quotas: [Y] }))
    expect(await loading).toBe(11)
    expect(usageState.quotas.a).toEqual({ R1: X })

    // The snapshot is newer than the event: the snapshot wins.
    snapshot = later()
    answer('GET /api/machines/a/api/quotas', snapshot.reply)
    loading = loadQuotas('a')
    lastSocket().serverSend(quotaOn('a', 12, X))
    snapshot.give(ok({ seq: 13, quotas: [Y] }))
    expect(await loading).toBe(13)
    expect(usageState.quotas.a).toEqual({ R1: Y })
    // This machine's quotas were not touched.
    expect(usageState.quotas.local).toEqual({})
  })

  it('the first connection starts each machine from its older snapshot (V4)', async () => {
    const lists = { a: ok({ sessions: [], seq: 9, run: 'R-a' }) }
    await signedIn([A], { lists, remote: { a: ok({ seq: 5, quotas: [] }) } })
    expect(sockets[0]!.url).toContain('since=3&run=R&m=a:R-a:5')

    resetSessions()
    sockets.length = 0
    await signedIn([A], { lists, remote: { a: error(502, 'MACHINE_UNREACHABLE', 'Lost.') } })
    expect(sockets[0]!.url).toContain('m=a:R-a:9')
  })

  it('a new account is asked for its e-mail', async () => {
    await signedIn([A])
    const account = (m: string, agentId: string) => ({
      machine: m,
      seq: ++eventSeq,
      type: 'agent.account',
      session: null,
      data: { agentId },
    })
    const old = later()
    answer('GET /api/agents/A1/account', mail('l@e.com'))
    answer('GET /api/machines/a/api/agents/R1/account', mail('x@e.com'))
    answer('GET /api/machines/a/api/agents/R2/account', mail('y@e.com'))
    answer('GET /api/machines/a/api/agents/R3/account', old.reply)
    await askEmails('local', ['A1'])
    await askEmails('a', ['R1', 'R2'])
    const asking = askEmails('a', ['R3'])

    lastSocket().serverSend(account('a', 'R1'))
    expect(usageState.emails).toEqual({ local: { A1: 'l@e.com' }, a: {} })
    expect(usageState.lastEmails).toEqual({ local: { A1: 'l@e.com' }, a: { R2: 'y@e.com' } })
    // Asked before the account changed: not taken.
    old.give(mail('old@e.com'))
    await asking
    expect(usageState.emails.a).toEqual({})
    answer('GET /api/machines/a/api/agents/R1/account', mail('new@e.com'))
    await askEmails('a', ['R1', 'R2'])
    expect(usageState.emails.a).toEqual({ R1: 'new@e.com', R2: 'y@e.com' })
    expect(usageState.lastEmails.a).toEqual({ R1: 'new@e.com', R2: 'y@e.com' })

    lastSocket().serverSend(account('gone', 'R1'))
    expect(usageState.emails.gone).toBeUndefined()
    expect(usageState.lastEmails.gone).toBeUndefined()
  })

  it("a machine's resync reads it again and forgets its e-mails (V5)", async () => {
    await signedIn([A])
    answer('GET /api/agents/A1/account', mail('l@e.com'))
    answer('GET /api/machines/a/api/agents/R1/account', mail('x@e.com'))
    await askEmails('local', ['A1'])
    await askEmails('a', ['R1'])
    const localQuotas = quotaPaths().filter((p) => p === '/api/quotas').length
    expect(remoteQuotaCalls('a')).toBe(1)

    lastSocket().serverSend(machineEvent('machine.resync', { id: 'a' }))
    await flushPromises()
    expect(remoteQuotaCalls('a')).toBe(2)
    expect(usageState.emails.a).toEqual({})
    expect(usageState.lastEmails.a).toEqual({ R1: 'x@e.com' })
    expect(usageState.emails.local).toEqual({ A1: 'l@e.com' })
    expect(quotaPaths().filter((p) => p === '/api/quotas').length).toBe(localQuotas)
  })

  it('a machine turning connected and compatible is read again (V5c)', async () => {
    const C = machine('c', 'tpu', { state: 'connecting' })
    await signedIn([machine('a', 'dev-box', { state: 'offline' }), machine('b', 'gpu', { compatible: false })])
    expect(quotaPaths()).toEqual(['/api/quotas'])
    answer('GET /api/machines/a/api/agents/R1/account', error(503, 'MACHINE_OFFLINE', 'offline'))
    await askEmails('a', ['R1'])
    expect(usageState.emails.a).toEqual({ R1: null })

    // (1) Back online.
    lastSocket().serverSend(machineEvent('machine.state', stateOf(A)))
    await flushPromises()
    expect(remoteQuotaCalls('a')).toBe(1)
    expect(usageState.emails.a).toEqual({})

    // (2) Compatible now.
    lastSocket().serverSend(machineEvent('machine.state', stateOf(machine('b', 'gpu'))))
    await flushPromises()
    expect(remoteQuotaCalls('b')).toBe(1)
    expect(usageState.emails.b).toEqual({})

    // (3) Added, then connected.
    answer('GET /api/machines', ok({ machines: [A, machine('b', 'gpu'), C], configHosts: [] }))
    answer('GET /api/machines/c/api/sessions', ok({ sessions: [], seq: 0, run: 'R-c' }))
    answer('GET /api/machines/c/api/agents', ok({ agents: [] }))
    answer('GET /api/machines/c/api/quotas', ok({ seq: 0, quotas: [] }))
    lastSocket().serverSend(machineEvent('machine.added', { id: 'c', name: 'tpu' }))
    await flushPromises()
    expect(remoteQuotaCalls('c')).toBe(0)
    lastSocket().serverSend(machineEvent('machine.state', stateOf(machine('c', 'tpu'))))
    await flushPromises()
    expect(remoteQuotaCalls('c')).toBe(1)
    expect(usageState.emails.c).toEqual({})

    // Not turning connected and compatible: neither read nor forgotten.
    answer('GET /api/machines/a/api/agents/R1/account', mail('x@e.com'))
    await askEmails('a', ['R1'])
    for (const state of ['connecting', 'offline', 'connected'] as const) {
      // The last one is connected again: read once more, as (1).
      const before = remoteQuotaCalls('a')
      lastSocket().serverSend(machineEvent('machine.state', stateOf(machine('a', 'dev-box', { state }))))
      await flushPromises()
      expect(remoteQuotaCalls('a'), state).toBe(state === 'connected' ? before + 1 : before)
      if (state !== 'connected') expect(usageState.emails.a, state).toEqual({ R1: 'x@e.com' })
    }
    // Already connected and compatible: an event that keeps it so reads nothing.
    const before = remoteQuotaCalls('a')
    lastSocket().serverSend(machineEvent('machine.state', stateOf(A)))
    await flushPromises()
    expect(remoteQuotaCalls('a')).toBe(before)
  })

  it('a failed e-mail is none, the last one read stays (V7)', async () => {
    await signedIn([A])
    answer(
      'GET /api/machines/a/api/agents/R1/account',
      mail('x@e.com'),
      error(503, 'MACHINE_OFFLINE', 'offline'),
    )
    answer('GET /api/machines/a/api/agents/R2/account', error(503, 'MACHINE_OFFLINE', 'offline'))
    await askEmails('a', ['R1'])
    lastSocket().serverSend(machineEvent('machine.resync', { id: 'a' }))
    await flushPromises()
    await askEmails('a', ['R1', 'R2'])
    expect(usageState.emails.a).toEqual({ R1: null, R2: null })
    expect(usageState.lastEmails.a).toEqual({ R1: 'x@e.com' })
    expect(session.phase).not.toBe('unreachable')
  })

  it("an answer asked before a machine's e-mails were forgotten is dropped", async () => {
    await signedIn([A])
    const first = later()
    answer('GET /api/machines/a/api/agents/R1/account', first.reply, mail('new@e.com'))
    const asked = askEmails('a', ['R1'])
    await flushPromises()
    lastSocket().serverSend(machineEvent('machine.resync', { id: 'a' }))
    await flushPromises()
    await askEmails('a', ['R1'])
    first.give(mail('old@e.com'))
    await asked
    expect(usageState.emails.a).toEqual({ R1: 'new@e.com' })
    expect(usageState.lastEmails.a).toEqual({ R1: 'new@e.com' })
  })

  it('signing out forgets every machine (V8)', async () => {
    await signedIn([A], { remote: { a: ok({ seq: 1, quotas: [quotaOf('R1', 10)] }) } })
    answer('GET /api/machines/a/api/agents/R1/account', mail('x@e.com'))
    await askEmails('a', ['R1'])
    expect(usageState.lastEmails.a).toEqual({ R1: 'x@e.com' })
    resetSessions()
    expect(usageState.quotas).toEqual({})
    expect(usageState.emails).toEqual({})
    expect(usageState.lastEmails).toEqual({})
  })

  it("keepQuotasOf keeps to one machine's agents (V9)", async () => {
    await signedIn([A], {
      local: { seq: 3, quotas: [quotaOf('R2', 1)] },
      remote: { a: ok({ seq: 1, quotas: [quotaOf('R1', 10), quotaOf('R2', 20)] }) },
    })
    keepQuotasOf('a', ['R1'])
    expect(Object.keys(usageState.quotas.a!)).toEqual(['R1'])
    expect(Object.keys(usageState.quotas.local!)).toEqual(['R2'])
  })

  it('a machine removed is forgotten', async () => {
    await signedIn([A], { remote: { a: ok({ seq: 1, quotas: [quotaOf('R1', 10)] }) } })
    answer('GET /api/machines/a/api/agents/R1/account', mail('x@e.com'))
    await askEmails('a', ['R1'])
    keepMachines(['local'])
    expect(usageState.quotas.a).toBeUndefined()
    expect(usageState.emails.a).toBeUndefined()
    expect(usageState.lastEmails.a).toBeUndefined()
    expect(usageState.quotas.local).toEqual({})
  })
})

describe('usage blocks (PRD-34)', () => {
  const row = (agentId: string, name = agentId) => ({ agentId, name })
  const mach = (
    id: string,
    name: string,
    rows: UsageRow[],
    kinds: Record<string, string> = {},
    state: UsageMachineState = 'ready',
  ): UsageMachine => ({ id, name, state, rows, kinds })
  const q = (agentId: string, usedBp: number, updatedAt: number | null = 100): AgentQuota => ({
    ...quotaOf(agentId, usedBp),
    updatedAt,
  })
  const none: UsageData = { quotas: {}, emails: {}, lastEmails: {} }
  const keys = (blocks: UsageBlock[]) =>
    blocks.map((b) => b.members.map((m) => `${m.machine}/${m.agentId}`).join('+'))

  it('labels show when more than one machine has a conversation (V10)', () => {
    const local = mach('local', 'This computer', [row('A1')])
    const a = mach('a', 'dev-box', [row('R1')])
    const empty = (id: string, name: string) => mach(id, name, [])
    const labels = (machines: UsageMachine[]) =>
      usageBlocks(machines, none, null).map((b) => b.labels)
    expect(labels([local, a, empty('b', 'gpu')])).toEqual([['This computer'], ['dev-box']])
    expect(labels([local, empty('a', 'dev-box'), empty('b', 'gpu')])).toEqual([[]])
    expect(labels([empty('local', 'This computer'), a, empty('b', 'gpu')])).toEqual([[]])
    expect(labels([empty('local', 'This computer'), empty('a', 'dev-box')])).toEqual([])
  })

  it("blocks follow the machines' order (V11)", () => {
    const blocks = usageBlocks(
      [
        mach('local', 'This computer', [row('A1'), row('A2')]),
        mach('a', 'dev-box', [row('R1')]),
        mach('b', 'gpu', [row('R2')]),
      ],
      none,
      null,
    )
    expect(keys(blocks)).toEqual(['local/A1', 'local/A2', 'a/R1', 'b/R2'])
    expect(blocks.map((b) => b.key)).toEqual(['local\nA1', 'local\nA2', 'a\nR1', 'b\nR2'])
  })

  it('offline and incompatible machines show a short word only (V12)', () => {
    const data: UsageData = {
      quotas: { a: { R1: q('R1', 1000) }, b: { R2: q('R2', 1000) } },
      emails: { a: { R1: 'x@e.com' }, b: { R2: 'y@e.com' } },
      lastEmails: { a: { R1: 'x@e.com' }, b: { R2: 'y@e.com' } },
    }
    const blocks = usageBlocks(
      [
        mach('local', 'This computer', [row('A1')]),
        mach('a', 'dev-box', [row('R1')], {}, 'offline'),
        mach('b', 'gpu', [row('R2')], {}, 'incompatible'),
      ],
      data,
      null,
    )
    expect(blocks.slice(1).map((b) => [b.labels, b.short, b.quota, b.email])).toEqual([
      [['dev-box · Offline'], 'offline', null, null],
      [['gpu · Incompatible'], 'incompatible', null, null],
    ])
  })

  it('one account on two machines is one block (V13, V14, V15)', () => {
    const A1 = q('A1', 1000, 100)
    const R1 = q('R1', 2000, 200)
    const data: UsageData = {
      quotas: { local: { A1 }, a: { R1 } },
      emails: { local: { A1: 'x@e.com' }, a: { R1: 'x@e.com' } },
      lastEmails: { local: { A1: 'x@e.com' }, a: { R1: 'x@e.com' } },
    }
    const local = mach('local', 'This computer', [row('A1', 'work')], { A1: 'claude' })
    const a = (state: UsageMachineState = 'ready') =>
      mach('a', 'dev-box', [row('R1', 'remote')], { R1: 'claude' }, state)
    const [both] = usageBlocks([local, a()], data, null)
    expect(both).toMatchObject({
      members: [
        { machine: 'local', agentId: 'A1', name: 'work' },
        { machine: 'a', agentId: 'R1', name: 'remote' },
      ],
      merged: true,
      labels: ['This computer', 'dev-box'],
      quota: R1,
      short: null,
      email: 'x@e.com',
    })
    expect(usageBlocks([local, a()], data, null)).toHaveLength(1)

    // a goes offline: its e-mail can't be asked, the last one read still merges.
    const away = { ...data, emails: { ...data.emails, a: { R1: null } } }
    const offline = usageBlocks([local, a('offline')], away, null)
    expect(offline).toHaveLength(1)
    expect(offline[0]).toMatchObject({
      labels: ['This computer', 'dev-box · Offline'],
      quota: A1,
      short: null,
      email: 'x@e.com',
    })

    // Every member offline: as one offline block.
    const twoAway: UsageData = {
      quotas: { a: { R1 }, b: { R2: q('R2', 1) } },
      emails: {},
      lastEmails: { a: { R1: 'x@e.com' }, b: { R2: 'x@e.com' } },
    }
    const gone = usageBlocks(
      [
        mach('local', 'This computer', []),
        a('offline'),
        mach('b', 'gpu', [row('R2')], { R2: 'claude' }, 'offline'),
      ],
      twoAway,
      null,
    )
    expect(gone).toHaveLength(1)
    expect(gone[0]).toMatchObject({
      merged: true,
      short: 'offline',
      quota: null,
      email: null,
      labels: ['dev-box · Offline', 'gpu · Offline'],
    })
  })

  it('what is not merged (V16)', () => {
    const local = (kind = 'claude') => mach('local', 'This computer', [row('A1')], { A1: kind })
    const a = mach('a', 'dev-box', [row('R1')], { R1: 'claude' })
    const last = (l: string | null | undefined, r: string | null | undefined): UsageData => ({
      ...none,
      lastEmails: {
        local: l === undefined ? {} : { A1: l },
        a: r === undefined ? {} : { R1: r },
      },
    })
    expect(usageBlocks([local(), a], last('x@e.com', 'y@e.com'), null)).toHaveLength(2)
    expect(usageBlocks([local('agy'), a], last('x@e.com', 'x@e.com'), null)).toHaveLength(2)
    expect(usageBlocks([local(), a], last('x@e.com', null), null)).toHaveLength(2)
    expect(usageBlocks([local(), a], last('x@e.com', undefined), null)).toHaveLength(2)
    expect(usageBlocks([local(), a], last(null, null), null)).toHaveLength(2)
    // An agent of no known kind.
    const unknown = mach('a', 'dev-box', [row('R1')])
    expect(usageBlocks([local(), unknown], last('x@e.com', 'x@e.com'), null)).toHaveLength(2)
    // Two agents of one machine.
    const two = mach('local', 'This computer', [row('A1'), row('A2')], { A1: 'claude', A2: 'claude' })
    const same: UsageData = { ...none, lastEmails: { local: { A1: 'x@e.com', A2: 'x@e.com' } } }
    expect(usageBlocks([two], same, null)).toHaveLength(2)
    // With a third machine, one of them merges with it, where the first member is.
    const withA: UsageData = { ...none, lastEmails: { ...same.lastEmails, a: { R1: 'x@e.com' } } }
    expect(keys(usageBlocks([two, a], withA, null))).toEqual(['local/A1+a/R1', 'local/A2'])
  })

  it("a merged block's numbers (V17)", () => {
    const agents = (id: string, name: string, agentId: string, state: UsageMachineState = 'ready') =>
      mach(id, name, [row(agentId)], { [agentId]: 'claude' }, state)
    const lastEmails = { local: { A1: 'x@e.com' }, a: { R1: 'x@e.com' } }
    const machines = [agents('local', 'This computer', 'A1'), agents('a', 'dev-box', 'R1')]
    const shown = (quotas: UsageData['quotas'], list = machines) =>
      usageBlocks(list, { quotas, emails: {}, lastEmails }, null)[0]!

    // Neither read yet: loading, and never signed in on a.
    const notSignedIn: AgentQuota = {
      agentId: 'R1',
      quota: null,
      updatedAt: null,
      error: { kind: 'not_signed_in', hint: null },
    }
    expect(shown({ a: { R1: notSignedIn } })).toMatchObject({ short: 'loading', quota: null })
    // The first connected one in the machines' order: here a, this one being away.
    const away = [agents('local', 'This computer', 'A1', 'offline'), agents('a', 'dev-box', 'R1')]
    expect(shown({ a: { R1: notSignedIn } }, away)).toMatchObject({
      short: 'not_signed_in',
      quota: notSignedIn,
    })
    // One never read, one at 300: that one.
    const R1 = q('R1', 3000, 300)
    expect(shown({ local: { A1: q('A1', 1, null) }, a: { R1 } })).toMatchObject({
      quota: R1,
      short: null,
    })
  })

  it('the current block, across machines (V18)', () => {
    const currentOf = (blocks: UsageBlock[]) => keys(blocks.filter((b) => b.current))
    const local = mach('local', 'This computer', [row('X')], { X: 'claude' })
    const a = mach('a', 'dev-box', [row('R1'), row('X')], { R1: 'claude', X: 'claude' })
    expect(currentOf(usageBlocks([local, a], none, { machine: 'a', agentId: 'R1' }))).toEqual([
      'a/R1',
    ])
    expect(currentOf(usageBlocks([local, a], none, { machine: 'a', agentId: 'X' }))).toEqual([
      'a/X',
    ])
    expect(currentOf(usageBlocks([local, a], none, null))).toEqual([])

    const merged: UsageData = {
      ...none,
      lastEmails: { local: { X: 'x@e.com' }, a: { R1: 'x@e.com' } },
    }
    expect(currentOf(usageBlocks([local, a], merged, { machine: 'local', agentId: 'X' }))).toEqual([
      'local/X+a/R1',
    ])
  })
})
