// The usage panel in the sidebar: where it sits, the title row that folds and opens it, which
// agents it draws for the address, the logos, the windows and their bars, the short words, the
// faded windows, the countdowns, the hovers and the account e-mails. Heights and widths are e2e's: jsdom has no
// layout.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import type { Agent, AgentQuota, MachineView, Quota, QuotaError, Session } from '../src/api'
import Sidebar from '../src/components/sidebar/Sidebar.vue'
import { agentLogos } from '../src/components/ui/agentLogos'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { sessionsState, startSessions } from '../src/sessions'
import { formatClock, resetUsage, usageState } from '../src/usage'
import { answer, calls, error, lastSocket, sessionOf, useFakeCore } from './harness'

useFakeCore()

// 2026-12-11T06:00:00Z
const NOW = 1796968800

const KEY = 'alweice-hub-usage-panel'

const agentOf = (id: string, kind: string, name: string): Agent => ({
  id,
  name,
  kind,
  kindName: kind,
  isDefaultDir: true,
  dirPath: `/h/.${name}`,
  status: 'ok',
  hint: null,
})
const AGENTS = [agentOf('A1', 'claude', 'work'), agentOf('A2', 'other', 'job')]

const CLAUDE: Quota = {
  groups: [
    {
      id: 'main',
      label: null,
      title: null,
      windows: [
        { id: '5h', label: '5h', usedBp: 2010, resetsAt: 1796979600 },
        { id: '7d', label: '7d', usedBp: 8680, resetsAt: 1797109200 },
        { id: 'model:Fable', label: 'Fable', usedBp: 0, resetsAt: 1797109200 },
      ],
    },
  ],
}
const GEMINI = {
  id: 'gemini',
  label: 'Gemini',
  title: 'Gemini Models: Gemini 4 Neon, Gemini 4 Flash',
  windows: [
    { id: '5h', label: '5h', usedBp: 30, resetsAt: 1796979600 },
    { id: '7d', label: '7d', usedBp: 514, resetsAt: 1797109200 },
  ],
}
const THIRD = {
  id: '3p',
  label: 'Claude/GPT',
  title: 'Claude and GPT models: Claude Opus 5.5, Claude Sonnet 5.5',
  windows: [
    { id: '5h', label: '5h', usedBp: 0, resetsAt: null },
    { id: '7d', label: '7d', usedBp: 0, resetsAt: null },
  ],
}
const AGY: Quota = { groups: [GEMINI, THIRD] }

const quotaOf = (
  agentId: string,
  quota: Quota | null,
  error: QuotaError | null = null,
  updatedAt: number | null = quota ? NOW - 600 : null,
): AgentQuota => ({ agentId, quota, updatedAt, error })

const S1 = () => sessionOf('S1')
const S2 = () => sessionOf('S2', { agentId: 'A2', agentName: 'job' })

let w: VueWrapper | undefined
let router: Router

afterEach(() => {
  w?.unmount()
  w = undefined
  vi.useRealTimers()
})

async function settle() {
  for (let i = 0; i < 4; i++) await flushPromises()
}

/** The sidebar alone at `path`, with these sessions on the list and these quotas known. */
async function mountSidebar(
  sessions: Session[] | null,
  quotas: AgentQuota[] = [],
  path = '/agents',
) {
  sessionsState.sessions = sessions
  sessionsState.agents = AGENTS
  sessionsState.hasAgents = true
  usageState.kinds = ['claude', 'other']
  usageState.quotas = { local: Object.fromEntries(quotas.map((q) => [q.agentId, q])) }
  router = makeRouter(createMemoryHistory())
  await router.push(path)
  w = mount(Sidebar, {
    props: { width: 280 },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
}

/** Goes to `path` and lets the sidebar follow. */
async function go(path: string) {
  await router.push(path)
  await settle()
}

const machineView = (id: string, name: string, over: Partial<MachineView> = {}): MachineView => ({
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
const DEV_BOX = machineView('a', 'dev-box')
const GPU_OFFLINE = machineView('b', 'gpu', { state: 'offline' })
const R1S = () => sessionOf('S9', { agentId: 'R1', agentName: 'remote' })
const R2S = () => sessionOf('S8', { agentId: 'R2', agentName: 'far' })
const ok = (body: unknown) => ({ status: 200, body })

/** The fields of machine `x` a `machine.state` event carries. */
const stateOf = (x: MachineView) => {
  const { name: _name, target: _target, os: _os, ...rest } = x
  return rest
}

let eventSeq = 100
/** A `machine.*` event of the local core. */
function machineEvent(type: string, data: object) {
  lastSocket().serverSend({ machine: 'local', seq: ++eventSeq, type, session: null, data })
}

/**
 * Signs in with these machines, each one's conversations, agents (this one's `AGENTS` unless
 * given) and quotas (none unless given) as said, connects the events and mounts the sidebar at
 * `path`.
 */
async function mountWithMachines(
  machines: MachineView[],
  lists: Record<string, Session[]>,
  agents: Record<string, Agent[]> = {},
  path = '/agents',
  quotas: Record<string, AgentQuota[]> = {},
) {
  session.phase = 'ready'
  session.signedIn = true
  answer('GET /api/sessions', ok({ sessions: lists.local ?? [], seq: 1, run: 'R' }))
  answer('GET /api/agents', ok({ agents: agents.local ?? AGENTS }))
  answer('GET /api/quotas', ok({ seq: 1, quotas: quotas.local ?? [] }))
  answer('GET /api/machines', ok({ machines, configHosts: [] }))
  for (const m of machines) {
    const away = m.state !== 'connected' || !m.compatible
    answer(
      `GET /api/machines/${m.id}/api/sessions`,
      ok({
        sessions: lists[m.id] ?? [],
        seq: 1,
        run: `R-${m.id}`,
        offline: m.state !== 'connected',
        incompatible: !m.compatible,
      }),
    )
    // Kept by the core from when it could read them.
    answer(`GET /api/machines/${m.id}/api/agents`, ok({ agents: agents[m.id] ?? [] }))
    answer(
      `GET /api/machines/${m.id}/api/quotas`,
      away
        ? error(503, 'MACHINE_OFFLINE', 'offline')
        : ok({ seq: 1, quotas: quotas[m.id] ?? [] }),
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
  router = makeRouter(createMemoryHistory())
  await router.push(path)
  w = mount(Sidebar, {
    props: { width: 280 },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
}

/** The panel open from the start, as this browser left it. */
const leftOpen = () => localStorage.setItem(KEY, '{"expanded":true}')

const panel = () => w!.find('[data-test=usage-panel]')
const toggle = () => w!.get('[data-test=usage-toggle]')
const rowOf = (agentId: string) => w!.get(`[data-test=usage-row][data-agent=${agentId}]`)
const drawnAgents = () =>
  w!.findAll('[data-test=usage-row]').map((r) => r.attributes('data-agent'))
const textsIn = (el: { findAll: VueWrapper['findAll'] }, t: string) =>
  el.findAll(`[data-test=${t}]`).map((n) => n.text())
const windowOf = (agentId: string, id: string) =>
  rowOf(agentId).get(`[data-test=usage-window][data-window="${id}"]`)
const fillOf = (agentId: string, id: string) =>
  windowOf(agentId, id).get('[data-test=usage-bar-fill]')
const widthOf = (el: { element: Element }) => (el.element as HTMLElement).style.width

function at(now: number) {
  vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] })
  vi.setSystemTime(now * 1000)
}

describe('usage panel', () => {
  it('the title row folds and opens the panel', async () => {
    at(NOW)
    await mountSidebar([])
    expect(panel().exists()).toBe(false)
    w!.unmount()
    await mountSidebar(null)
    expect(panel().exists()).toBe(false)
    w!.unmount()

    await mountSidebar([S1()], [quotaOf('A1', CLAUDE)])
    const aside = w!.get('[data-test=sidebar]').element
    const el = panel().element
    expect(el.parentElement).toBe(aside)
    expect(el.getAttribute('aria-label')).toBe('Usage')
    expect(el.previousElementSibling!.classList.contains('overflow-y-auto')).toBe(true)
    expect(el.nextElementSibling!.querySelector('[data-test=agent-settings]')).not.toBeNull()

    expect(toggle().element.tagName).toBe('BUTTON')
    expect(toggle().text()).toBe('Usage')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(toggle().element.closest('[data-test=usage-body]')).toBeNull()
    expect(toggle().findAll('svg')).toHaveLength(1)
    const chevron = () => toggle().get('svg')
    expect(chevron().classes()).not.toContain('rotate-90')
    expect(drawnAgents()).toEqual([])

    await toggle().trigger('click')
    expect(toggle().attributes('aria-expanded')).toBe('true')
    expect(chevron().classes()).toContain('rotate-90')
    expect(localStorage.getItem(KEY)).toBe('{"expanded":true}')
    expect(drawnAgents()).toEqual(['A1'])

    await toggle().trigger('click')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(chevron().classes()).not.toContain('rotate-90')
    expect(localStorage.getItem(KEY)).toBe('{"expanded":false}')
    expect(drawnAgents()).toEqual([])
    w!.unmount()

    // Left open: open as soon as it is drawn.
    leftOpen()
    await mountSidebar([S1()], [quotaOf('A1', CLAUDE)])
    expect(toggle().attributes('aria-expanded')).toBe('true')
    expect(drawnAgents()).toEqual(['A1'])

    // The search does not take a row away.
    await w!.get('[data-test=search]').setValue('nothing like it')
    expect(w!.find('[data-test=no-matching]').exists()).toBe(true)
    expect(drawnAgents()).toEqual(['A1'])
  })

  it("folded, the panel shows the conversation's agent", async () => {
    at(NOW)
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)], '/sessions/S1')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(drawnAgents()).toEqual(['A1'])
    await go('/sessions/S2')
    expect(drawnAgents()).toEqual(['A2'])
  })

  it('folded with no conversation, only the title row', async () => {
    at(NOW)
    const quotas = [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)]
    for (const path of ['/', '/agents', '/sessions/nope']) {
      await mountSidebar([S1(), S2()], quotas, path)
      expect(panel().exists(), path).toBe(true)
      expect(w!.find('[data-test=usage-toggle]').exists(), path).toBe(true)
      expect(drawnAgents(), path).toEqual([])
      w!.unmount()
    }
    await mountSidebar([S1(), S2()], quotas, '/')
    await toggle().trigger('click')
    expect(drawnAgents()).toEqual(['A1', 'A2'])
  })

  it('open, all agents and the current one', async () => {
    at(NOW)
    leftOpen()
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)], '/sessions/S2')
    expect(drawnAgents()).toEqual(['A1', 'A2'])
    const current = () => w!.findAll('[data-test=usage-current]')
    expect(current()).toHaveLength(1)
    expect(rowOf('A2').findAll('[data-test=usage-current]')).toHaveLength(1)
    expect(current()[0]!.text()).toBe('Current')

    await go('/')
    expect(current()).toHaveLength(0)
    await go('/sessions/nope')
    expect(current()).toHaveLength(0)

    await go('/sessions/S2')
    expect(current()).toHaveLength(1)
    await toggle().trigger('click')
    expect(drawnAgents()).toEqual(['A2'])
    expect(current()).toHaveLength(0)
  })

  it('each agent shows its logo and name', async () => {
    at(NOW)
    leftOpen()
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    const name = rowOf('A1').get('[data-test=usage-name]')
    expect(name.text()).toBe('work')
    expect(name.attributes('data-tip')).toBe('work')
    expect(name.classes()).toContain('truncate')
    const logo = name.element.previousElementSibling!
    expect(logo.tagName.toLowerCase()).toBe('svg')
    expect(logo.getAttribute('width')).toBe('13')
    expect(logo.getAttribute('height')).toBe('13')
    expect(logo.querySelector('path')!.getAttribute('fill')).toBe(agentLogos.claude!.color)

    // A kind with no brand mark: the terminal icon.
    const other = rowOf('A2').get('[data-test=usage-name]').element.previousElementSibling!
    expect(other.tagName.toLowerCase()).toBe('svg')
    expect(other.querySelector('path[fill]')).toBeNull()
  })

  it("a Claude agent's windows", async () => {
    at(NOW)
    await mountSidebar([S1()], [quotaOf('A1', CLAUDE)], '/sessions/S1')
    const row = rowOf('A1')
    expect(textsIn(row, 'usage-window-label')).toEqual(['5h', '7d', 'Fable'])
    expect(textsIn(row, 'usage-percent')).toEqual(['20%', '86%', '0%'])
    expect(textsIn(row, 'usage-reset')).toEqual(['3h 0m', '1d 15h', '1d 15h'])
    expect(row.findAll('[data-test=usage-bar-fill]').map(widthOf)).toEqual(['20.1%', '86.8%', '0%'])
    expect(windowOf('A1', '5h').get('[data-test=usage-percent]').classes()).toContain('text-rail-fg')
    expect(fillOf('A1', '5h').classes()).toContain('bg-accent')
    expect(windowOf('A1', '7d').get('[data-test=usage-percent]').classes()).toContain('text-caution')
    expect(fillOf('A1', '7d').classes()).toContain('bg-caution')
    for (const win of row.findAll('[data-test=usage-window]')) {
      expect(win.attributes('tabindex')).toBe('0')
      expect(win.classes()).not.toContain('opacity-45')
    }
    expect(row.findAll('[data-test=usage-group-label]')).toHaveLength(0)
    w!.unmount()

    // Only 5h and 7d: two windows, no empty third.
    const two: Quota = {
      groups: [{ ...CLAUDE.groups[0]!, windows: CLAUDE.groups[0]!.windows.slice(0, 2) }],
    }
    await mountSidebar([S1()], [quotaOf('A1', two)], '/sessions/S1')
    expect(rowOf('A1').findAll('[data-test=usage-window]')).toHaveLength(2)
  })

  it('bars stay in their track', async () => {
    at(NOW)
    const quota: Quota = {
      groups: [
        {
          id: 'main',
          label: null,
          title: null,
          windows: [
            { id: 'over', label: '5h', usedBp: 12000, resetsAt: NOW + 3600 },
            { id: 'reset', label: '7d', usedBp: 9800, resetsAt: NOW - 1 },
          ],
        },
      ],
    }
    await mountSidebar([S1()], [quotaOf('A1', quota)], '/sessions/S1')
    const over = windowOf('A1', 'over')
    expect(over.get('[data-test=usage-percent]').text()).toBe('120%')
    expect(over.get('[data-test=usage-percent]').classes()).toContain('text-error')
    expect(widthOf(fillOf('A1', 'over'))).toBe('100%')
    expect(fillOf('A1', 'over').classes()).toContain('bg-error')

    const reset = windowOf('A1', 'reset')
    expect(reset.get('[data-test=usage-percent]').text()).toBe('0%')
    expect(reset.get('[data-test=usage-reset]').text()).toBe('—')
    expect(widthOf(fillOf('A1', 'reset'))).toBe('0%')
    expect(fillOf('A1', 'reset').classes()).toContain('bg-accent')
    expect(reset.get('[data-test=usage-percent]').classes()).toContain('text-rail-fg')
  })

  it("an agy agent's groups", async () => {
    at(NOW)
    await mountSidebar([S1(), S2()], [quotaOf('A2', AGY)], '/sessions/S2')
    const row = rowOf('A2')
    const labels = row.findAll('[data-test=usage-group-label]')
    expect(labels.map((l) => l.text())).toEqual(['Gemini', 'Claude/GPT'])
    expect(labels.map((l) => l.attributes('data-tip'))).toEqual([GEMINI.title, THIRD.title])
    expect(textsIn(row, 'usage-window-label')).toEqual(['5h', '7d', '5h', '7d'])
    expect(textsIn(row, 'usage-percent')).toEqual(['0%', '5%', '0%', '0%'])
    expect(textsIn(row, 'usage-reset').slice(2)).toEqual(['—', '—'])
    // The windows follow their group's label, in the order they are in.
    const order = row
      .findAll('[data-test=usage-group-label], [data-test=usage-window]')
      .map((n) => (n.attributes('data-test') === 'usage-window' ? 'w' : n.text()))
    expect(order).toEqual(['Gemini', 'w', 'w', 'Claude/GPT', 'w', 'w'])
    w!.unmount()

    await mountSidebar([S1(), S2()], [quotaOf('A2', { groups: [GEMINI] })], '/sessions/S2')
    expect(rowOf('A2').findAll('[data-test=usage-group-label]')).toHaveLength(1)
    expect(rowOf('A2').findAll('[data-test=usage-window]')).toHaveLength(2)
    w!.unmount()

    await mountSidebar([S1(), S2()], [quotaOf('A2', { groups: [] })], '/sessions/S2')
    expect(rowOf('A2').findAll('[data-test=usage-window]')).toHaveLength(0)
    expect(rowOf('A2').get('[data-test=usage-short]').text()).toBe('Unavailable')
    expect(rowOf('A2').get('[data-test=usage-short]').attributes('data-tip')).toBeUndefined()
  })

  it('short words', async () => {
    at(NOW)
    const short = () => rowOf('A1').get('[data-test=usage-short]')
    const cases: [AgentQuota[], string, string | undefined][] = [
      [[], 'Loading…', undefined],
      [[quotaOf('A1', null)], 'Loading…', undefined],
      [
        [quotaOf('A1', null, { kind: 'not_signed_in', hint: 'Run claude to sign in' })],
        'Not signed in',
        'Run claude to sign in',
      ],
      [
        [quotaOf('A1', null, { kind: 'unavailable', message: 'rate limited' })],
        'Unavailable',
        'rate limited',
      ],
      [
        [quotaOf('A1', null, { kind: 'stale' })],
        'Unavailable',
        'updates when this account runs again',
      ],
    ]
    for (const [quotas, text, tip] of cases) {
      await mountSidebar([S1()], quotas, '/sessions/S1')
      expect(short().text(), text).toBe(text)
      expect(short().attributes('data-tip'), text).toBe(tip)
      expect(short().classes()).toContain('text-rail-faint')
      expect(short().attributes('tabindex')).toBe('0')
      // Under the name, in the agent's block.
      const children = [...rowOf('A1').element.children]
      const nameAt = children.findIndex((c) => c.querySelector('[data-test=usage-name]'))
      expect(children.indexOf(short().element)).toBeGreaterThan(nameAt)
      expect(nameAt).toBeGreaterThanOrEqual(0)
      expect(rowOf('A1').findAll('[data-test=usage-window]')).toHaveLength(0)
      w!.unmount()
    }
  })

  it('failed reads fade the windows', async () => {
    at(NOW)
    const U = NOW - 1200
    await mountSidebar(
      [S1()],
      [quotaOf('A1', CLAUDE, { kind: 'unavailable', message: 'rate limited' }, U)],
      '/sessions/S1',
    )
    expect(textsIn(rowOf('A1'), 'usage-percent')).toEqual(['20%', '86%', '0%'])
    expect(rowOf('A1').findAll('[data-test=usage-bar-fill]')).toHaveLength(3)
    const windows = () => rowOf('A1').findAll('[data-test=usage-window]')
    expect(windows()).toHaveLength(3)
    expect(windows().every((x) => x.classes('opacity-45'))).toBe(true)
    expect(windowOf('A1', '5h').attributes('data-tip')).toBe(
      `${formatClock(1796979600)} · Updated ${formatClock(U)} · rate limited`,
    )

    usageState.quotas = { local: { A1: quotaOf('A1', CLAUDE, { kind: 'stale' }, U) } }
    await nextTick()
    expect(windowOf('A1', '5h').attributes('data-tip')).toContain(
      'updates when this account runs again',
    )

    usageState.quotas = {
      local: {
        A1: quotaOf('A1', CLAUDE, { kind: 'not_signed_in', hint: 'Run claude to sign in' }, U),
      },
    }
    await nextTick()
    expect(windowOf('A1', '5h').attributes('data-tip')).toContain('Run claude to sign in')
    expect(windowOf('A1', '5h').attributes('data-tip')).not.toContain('Not signed in')

    usageState.quotas = { local: { A1: quotaOf('A1', CLAUDE, null, U) } }
    await nextTick()
    expect(w!.findAll('.opacity-45')).toHaveLength(0)
    expect(windowOf('A1', '5h').attributes('data-tip')).toBe(formatClock(1796979600))
  })

  it('countdowns tick', async () => {
    at(NOW)
    const soon: Quota = {
      groups: [
        {
          id: 'main',
          label: null,
          title: null,
          windows: [{ id: '5h', label: '5h', usedBp: 9800, resetsAt: NOW + 61 }],
        },
      ],
    }
    await mountSidebar([S1()], [quotaOf('A1', soon)], '/sessions/S1')
    const win = () => windowOf('A1', '5h')
    const percent = () => win().get('[data-test=usage-percent]')
    expect(win().get('[data-test=usage-reset]').text()).toBe('1m')
    expect(percent().text()).toBe('98%')
    expect(percent().classes()).toContain('text-error')

    vi.advanceTimersByTime(2000)
    await nextTick()
    expect(win().get('[data-test=usage-reset]').text()).toBe('<1m')

    vi.advanceTimersByTime(60_000)
    await nextTick()
    expect(win().get('[data-test=usage-reset]').text()).toBe('—')
    expect(percent().text()).toBe('0%')
    expect(percent().classes()).not.toContain('text-error')
    expect(percent().classes()).not.toContain('text-caution')
    expect(widthOf(fillOf('A1', '5h'))).toBe('0%')
    expect(win().attributes('data-tip')).toBeUndefined()
  })

  it('tips', async () => {
    at(NOW)
    leftOpen()
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    expect(windowOf('A1', '5h').attributes('data-tip')).toBe(formatClock(1796979600))
    expect(windowOf('A1', '7d').attributes('data-tip')).toBe(formatClock(1797109200))
    // No reset: no hover.
    const third = rowOf('A2').findAll('[data-test=usage-window]').slice(2)
    expect(third.map((x) => x.attributes('data-tip'))).toEqual([undefined, undefined])
    // Claude's kind first, then the other.
    expect(drawnAgents()).toEqual(['A1', 'A2'])
  })

  it('an agent with no conversation left forgets its quota', async () => {
    at(NOW)
    leftOpen()
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    sessionsState.sessions = [S1()]
    await nextTick()
    expect(w!.findAll('[data-test=usage-row]')).toHaveLength(1)
    expect(Object.keys(usageState.quotas.local!)).toEqual(['A1'])
    // While the list loads, nothing is forgotten.
    sessionsState.sessions = null
    await nextTick()
    expect(Object.keys(usageState.quotas.local!)).toEqual(['A1'])
    expect(panel().exists()).toBe(false)
    w!.unmount()

    // Folded, the agents not drawn keep their numbers.
    localStorage.removeItem(KEY)
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)], '/')
    expect(drawnAgents()).toEqual([])
    expect(Object.keys(usageState.quotas.local!).sort()).toEqual(['A1', 'A2'])
  })

  it('no narrow mode', async () => {
    at(NOW)
    leftOpen()
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    expect(panel().attributes('data-compact')).toBeUndefined()
    const hidden = panel().findAll('[aria-hidden=true]')
    expect(hidden.length).toBeGreaterThan(0)
    expect(hidden.every((h) => h.element.tagName.toLowerCase() === 'svg')).toBe(true)
    for (const win of panel().findAll('[data-test=usage-window]')) {
      expect(win.findAll('[data-test=usage-percent]')).toHaveLength(1)
    }
  })
})

describe('usage panel e-mails', () => {
  const mail = (email: string | null) => ({ status: 200, body: { email } })
  const accountCalls = () => calls.filter((c) => c.path.endsWith('/account')).map((c) => c.path)
  const emailOf = (agentId: string) => rowOf(agentId).find('[data-test=usage-email]')

  it('the e-mail goes under the name', async () => {
    at(NOW)
    leftOpen()
    answer('GET /api/agents/A1/account', mail('a@example.com'))
    await mountSidebar([S1(), S2()], [quotaOf('A1', CLAUDE), quotaOf('A2', null)])
    const email = rowOf('A1').get('[data-test=usage-email]')
    expect(email.text()).toBe('a@example.com')
    expect(email.attributes('data-tip')).toBe('a@example.com')
    expect(email.classes()).toEqual(expect.arrayContaining(['truncate', 'text-rail-muted']))
    const children = [...rowOf('A1').element.children]
    const nameAt = children.findIndex((c) => c.querySelector('[data-test=usage-name]'))
    const firstWindow = children.findIndex((c) => c.matches('[data-test=usage-window]'))
    expect(nameAt).toBeGreaterThanOrEqual(0)
    expect(children.indexOf(email.element)).toBe(nameAt + 1)
    expect(firstWindow).toBeGreaterThan(nameAt + 1)
    expect(children[nameAt]!.contains(email.element)).toBe(false)
    // A2 has no e-mail: no line.
    expect(emailOf('A2').exists()).toBe(false)
    w!.unmount()

    // Markup in the e-mail is text.
    answer('GET /api/agents/A1/account', mail('<b>a</b>@example.com'))
    resetUsage()
    await mountSidebar([S1()], [], '/sessions/S1')
    const marked = rowOf('A1').get('[data-test=usage-email]')
    expect(marked.find('b').exists()).toBe(false)
    expect(marked.text()).toBe('<b>a</b>@example.com')
  })

  it('no e-mail, no line', async () => {
    at(NOW)
    session.phase = 'ready'
    leftOpen()
    answer('GET /api/agents/A1/account', mail(null))
    answer('GET /api/agents/A2/account', error(500, 'INTERNAL', 'Internal error.'))
    answer('GET /api/agents/A3/account', error(404, 'NOT_FOUND', 'Agent not found.'))
    const S3 = sessionOf('S3', { agentId: 'A3', agentName: 'gone' })
    await mountSidebar([S1(), S2(), S3], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    expect(accountCalls().sort()).toEqual([
      '/api/agents/A1/account',
      '/api/agents/A2/account',
      '/api/agents/A3/account',
    ])
    for (const id of ['A1', 'A2', 'A3']) expect(emailOf(id).exists(), id).toBe(false)
    expect(rowOf('A1').findAll('[data-test=usage-window]')).toHaveLength(3)
    expect(rowOf('A2').findAll('[data-test=usage-window]')).toHaveLength(4)
    expect(rowOf('A3').get('[data-test=usage-short]').text()).toBe('Loading…')
    expect(session.phase).not.toBe('unreachable')
  })

  it('the e-mail shows whatever the quota is', async () => {
    at(NOW)
    answer('GET /api/agents/A1/account', mail('a@example.com'))
    const cases: [string, AgentQuota[]][] = [
      ['loading', []],
      ['not signed in', [quotaOf('A1', null, { kind: 'not_signed_in', hint: null })]],
      ['unavailable', [quotaOf('A1', null, { kind: 'unavailable', message: 'rate limited' })]],
      ['faded', [quotaOf('A1', CLAUDE, { kind: 'unavailable', message: 'rate limited' })]],
    ]
    for (const [what, quotas] of cases) {
      await mountSidebar([S1()], quotas, '/sessions/S1')
      const email = rowOf('A1').get('[data-test=usage-email]')
      expect(email.text(), what).toBe('a@example.com')
      for (let el: Element | null = email.element; el; el = el.parentElement) {
        expect(el.classList.contains('opacity-45'), what).toBe(false)
      }
      w!.unmount()
    }
    // The last case did fade its windows.
    await mountSidebar([S1()], cases[3]![1], '/sessions/S1')
    expect(rowOf('A1').findAll('.opacity-45').length).toBeGreaterThan(0)
  })

  it("every row of each machine connected and compatible is asked, folded too (V6)", async () => {
    at(NOW)
    answer('GET /api/agents/A1/account', mail('a@example.com'))
    answer('GET /api/agents/A2/account', mail('b@example.com'))
    answer('GET /api/machines/a/api/agents/R1/account', mail('r@example.com'))
    await mountWithMachines(
      [DEV_BOX, GPU_OFFLINE],
      { local: [S1(), S2()], a: [R1S()], b: [R2S()] },
      { a: [agentOf('R1', 'claude', 'remote')], b: [agentOf('R2', 'claude', 'far')] },
      '/sessions/S1',
    )
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(accountCalls().sort()).toEqual([
      '/api/agents/A1/account',
      '/api/agents/A2/account',
      '/api/machines/a/api/agents/R1/account',
    ])

    // Opening and folding again asks nothing more.
    for (let i = 0; i < 2; i++) {
      await toggle().trigger('click')
      await settle()
    }
    expect(accountCalls()).toHaveLength(3)
    expect(usageState.emails).toEqual({
      local: { A1: 'a@example.com', A2: 'b@example.com' },
      a: { R1: 'r@example.com' },
    })
  })

  it("a machine's resync asks its e-mails again (V5b)", async () => {
    at(NOW)
    await mountWithMachines(
      [DEV_BOX],
      { local: [S1()], a: [R1S()] },
      { a: [agentOf('R1', 'claude', 'remote')] },
    )
    const r1 = '/api/machines/a/api/agents/R1/account'
    expect(accountCalls().filter((p) => p === r1)).toHaveLength(1)
    expect(accountCalls().filter((p) => p === '/api/agents/A1/account')).toHaveLength(1)

    machineEvent('machine.resync', { id: 'a' })
    await settle()
    expect(accountCalls().filter((p) => p === r1)).toHaveLength(2)
    expect(accountCalls().filter((p) => p === '/api/agents/A1/account')).toHaveLength(1)
  })

  it('a machine turning connected and compatible has its e-mails asked (V5c)', async () => {
    at(NOW)
    await mountWithMachines(
      [{ ...DEV_BOX, state: 'offline' }, { ...GPU_OFFLINE, state: 'connected', compatible: false }],
      { local: [S1()], a: [R1S()], b: [R2S()] },
      { a: [agentOf('R1', 'claude', 'remote')], b: [agentOf('R2', 'claude', 'far')] },
    )
    const remote = () => accountCalls().filter((p) => p.startsWith('/api/machines/'))
    expect(remote()).toEqual([])

    machineEvent('machine.state', { ...stateOf(DEV_BOX), state: 'connecting' })
    await settle()
    expect(remote()).toEqual([])
    machineEvent('machine.state', stateOf(DEV_BOX))
    await settle()
    expect(remote()).toEqual(['/api/machines/a/api/agents/R1/account'])

    machineEvent('machine.state', stateOf({ ...GPU_OFFLINE, state: 'connected' }))
    await settle()
    expect(remote()).toEqual([
      '/api/machines/a/api/agents/R1/account',
      '/api/machines/b/api/agents/R2/account',
    ])
  })

  it('e-mails are asked once a page', async () => {
    at(NOW)
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/agents/A1/account', mail('a@example.com'))
    await mountSidebar([S1()], [quotaOf('A1', CLAUDE)], '/sessions/S1')
    expect(accountCalls()).toEqual(['/api/agents/A1/account'])

    answer('GET /api/sessions', { status: 200, body: { sessions: [S1()], seq: 1, run: 'R' } })
    answer('GET /api/agents', { status: 200, body: { agents: AGENTS } })
    await startSessions()
    await settle()
    expect(accountCalls()).toHaveLength(1)
    expect(emailOf('A1').text()).toBe('a@example.com')

    resetUsage()
    await settle()
    expect(accountCalls()).toEqual(['/api/agents/A1/account', '/api/agents/A1/account'])
    expect(emailOf('A1').text()).toBe('a@example.com')
  })
})
