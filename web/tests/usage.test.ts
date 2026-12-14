// The agents' quota: the snapshot and agent.quota, the first connection's since, the order of
// the rows, what a window shows at a given time and whether the panel is open.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import {
  getAgentAccount,
  type Agent,
  type AgentQuota,
  type QuotaWindow,
  type Session,
} from '../src/api'
import { session } from '../src/session'
import { resetSessions, sessionsState, startSessions } from '../src/sessions'
import {
  askEmails,
  formatClock,
  formatCountdown,
  loadQuotas,
  panelAgents,
  readPanelExpanded,
  resetUsage,
  savePanelExpanded,
  usageRows,
  usageState,
  windowView,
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
    expect(usageState.quotas.A1).toEqual(Y)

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
    expect(usageState.quotas.A1).toEqual(X)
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
    expect(usageState.quotas.A1).toEqual(first)
    expect(usageState.kinds).toEqual(['claude', 'agy'])

    // No newer than the snapshot: dropped.
    lastSocket().serverSend(quotaEvent(9, quotaOf('A1', 3000)))
    expect(usageState.quotas.A1).toEqual(first)
    // Newer: replaces it.
    const next = quotaOf('A1', 4000)
    lastSocket().serverSend(quotaEvent(11, next))
    expect(usageState.quotas.A1).toEqual(next)
    // Another event of no session changes nothing.
    lastSocket().serverSend({
      machine: 'local',
      seq: 12,
      type: 'agent.other',
      session: null,
      data: quotaOf('A1', 5000),
    })
    expect(usageState.quotas.A1).toEqual(next)
    // Another machine's quota is PRD-34's: dropped, also with a newer seq.
    lastSocket().serverSend({ ...quotaEvent(50, quotaOf('A1', 6000)), machine: 'a' })
    expect(usageState.quotas.A1).toEqual(next)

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
    expect(usageState.quotas.A1).toEqual(X)

    // The snapshot is newer than the event: the snapshot wins.
    snapshot = later()
    answer('GET /api/quotas', snapshot.reply)
    loading = loadQuotas()
    lastSocket().serverSend(quotaEvent(12, X))
    snapshot.give({ status: 200, body: { seq: 13, quotas: [Y] } })
    expect(await loading).toBe(13)
    expect(usageState.quotas.A1).toEqual(Y)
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

  it('the panel draws the selected agent folded, all open', () => {
    const a = { agentId: 'a', name: 'A' }
    const b = { agentId: 'b', name: 'B' }
    const rows = [a, b]
    expect(panelAgents(rows, 'b', false)).toEqual([b])
    expect(panelAgents(rows, 'b', true)).toEqual([a, b])
    expect(panelAgents(rows, null, false)).toEqual([])
    expect(panelAgents(rows, null, true)).toEqual([a, b])
    expect(panelAgents(rows, 'x', false)).toEqual([])
    expect(panelAgents(rows, 'x', true)).toEqual([a, b])
    for (const [id, expanded] of [['b', false], ['b', true], [null, false], [null, true]] as const) {
      expect(panelAgents([], id, expanded), `${id} ${expanded}`).toEqual([])
    }
    // A new array: changing it leaves the rows as they are.
    const drawn = panelAgents(rows, null, true)
    expect(drawn).not.toBe(rows)
    drawn.pop()
    expect(rows).toEqual([a, b])
  })
})

describe('account e-mails', () => {
  const accountCalls = () => calls.filter((c) => c.path.endsWith('/account')).map((c) => c.path)
  const mail = (email: string | null) => ({ status: 200, body: { email } })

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
    const first = askEmails(['A1', 'A1', 'A2'])
    const second = askEmails(['A1'])
    await flushPromises()
    expect(accountCalls()).toEqual(['/api/agents/A1/account', '/api/agents/A2/account'])
    a1.give(mail('a@example.com'))
    await Promise.all([first, second])
    expect(usageState.emails).toEqual({ A1: 'a@example.com', A2: null })
    await askEmails(['A1', 'A2'])
    expect(accountCalls()).toHaveLength(2)
  })

  it('account e-mail failures are null', async () => {
    session.phase = 'ready'
    answer('GET /api/agents/A1/account', error(500, 'INTERNAL', 'Internal error.'))
    answer('GET /api/agents/A2/account', error(404, 'NOT_FOUND', 'Agent not found.'))
    answer('GET /api/agents/A3/account', 'network-error')
    await askEmails(['A1', 'A2', 'A3'])
    expect(usageState.emails).toEqual({ A1: null, A2: null, A3: null })
    expect(session.phase).not.toBe('unreachable')
  })

  it('signing out drops e-mails', async () => {
    const a1 = later()
    answer('GET /api/agents/A1/account', a1.reply, mail('b@example.com'))
    const asked = askEmails(['A1'])
    await flushPromises()
    resetUsage()
    a1.give(mail('a@example.com'))
    await asked
    expect(usageState.emails).toEqual({})
    await askEmails(['A1'])
    expect(accountCalls()).toEqual(['/api/agents/A1/account', '/api/agents/A1/account'])
    expect(usageState.emails).toEqual({ A1: 'b@example.com' })
  })

  it('a quota reload keeps the e-mail answer', async () => {
    const a1 = later()
    answer('GET /api/agents/A1/account', a1.reply)
    const asked = askEmails(['A1'])
    await flushPromises()
    await loadQuotas()
    a1.give(mail('a@example.com'))
    await asked
    expect(usageState.emails).toEqual({ A1: 'a@example.com' })
  })
})
