// The usage panel in the sidebar: where it sits, the rows, the windows, the short words, the
// faded rings, the countdowns and the hovers. The width (and so the narrow mode) is e2e's: jsdom
// has no layout.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { nextTick } from 'vue'
import { createMemoryHistory } from 'vue-router'
import type { Agent, AgentQuota, Quota, QuotaError, Session } from '../src/api'
import Sidebar from '../src/components/sidebar/Sidebar.vue'
import { makeRouter } from '../src/router'
import { sessionsState } from '../src/sessions'
import { formatClock, usageState } from '../src/usage'
import { sessionOf, useFakeCore } from './harness'

useFakeCore()

// 2026-12-11T06:00:00Z
const NOW = 1796968800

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

let w: VueWrapper | undefined

afterEach(() => {
  w?.unmount()
  w = undefined
  vi.useRealTimers()
})

async function settle() {
  for (let i = 0; i < 4; i++) await flushPromises()
}

/** The sidebar alone, with these sessions on the list and these quotas known. */
async function mountSidebar(sessions: Session[] | null, quotas: AgentQuota[] = []) {
  sessionsState.sessions = sessions
  sessionsState.agents = AGENTS
  sessionsState.hasAgents = true
  usageState.kinds = ['claude', 'other']
  usageState.quotas = Object.fromEntries(quotas.map((q) => [q.agentId, q]))
  const router = makeRouter(createMemoryHistory())
  await router.push('/agents')
  w = mount(Sidebar, {
    props: { width: 280 },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
}

const panel = () => w!.find('[data-test=usage-panel]')
const rowOf = (agentId: string) => w!.get(`[data-test=usage-row][data-agent=${agentId}]`)
const textsIn = (el: { findAll: VueWrapper['findAll'] }, t: string) =>
  el.findAll(`[data-test=${t}]`).map((n) => n.text())
const windowOf = (agentId: string, id: string) =>
  rowOf(agentId).get(`[data-test=usage-window][data-window="${id}"]`)

function at(now: number) {
  vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] })
  vi.setSystemTime(now * 1000)
}

describe('usage panel', () => {
  it('the panel sits above the footer', async () => {
    at(NOW)
    await mountSidebar([])
    expect(panel().exists()).toBe(false)
    w!.unmount()
    await mountSidebar(null)
    expect(panel().exists()).toBe(false)
    w!.unmount()

    await mountSidebar([sessionOf('S1')], [quotaOf('A1', CLAUDE)])
    const aside = w!.get('[data-test=sidebar]').element
    const el = panel().element
    expect(el.parentElement).toBe(aside)
    expect(el.getAttribute('aria-label')).toBe('Usage')
    expect(el.previousElementSibling!.classList.contains('overflow-y-auto')).toBe(true)
    expect(el.nextElementSibling!.querySelector('[data-test=agent-settings]')).not.toBeNull()

    // The search does not take a row away.
    await w!.get('[data-test=search]').setValue('nothing like it')
    expect(w!.find('[data-test=no-matching]').exists()).toBe(true)
    expect(w!.findAll('[data-test=usage-row]')).toHaveLength(1)
  })

  it('a Claude row', async () => {
    at(NOW)
    await mountSidebar([sessionOf('S1')], [quotaOf('A1', CLAUDE)])
    const row = rowOf('A1')
    expect(row.get('[data-test=usage-name]').text()).toBe('work')
    expect(row.findAll('[data-test=usage-line]')).toHaveLength(1)
    const line = row.get('[data-test=usage-line]')
    expect(textsIn(line, 'usage-window-label')).toEqual(['5h', '7d', 'Fable'])
    expect(textsIn(line, 'usage-percent')).toEqual(['20%', '86%', '0%'])
    expect(textsIn(line, 'usage-reset')).toEqual(['3h 0m', '1d 15h', '1d 15h'])
    expect(windowOf('A1', '7d').classes()).toContain('text-caution')
    expect(windowOf('A1', '5h').classes()).toContain('text-rail-muted')
    expect(windowOf('A1', '5h').attributes('tabindex')).toBe('0')
    expect(row.findAll('[data-test=usage-group-label]')).toHaveLength(0)
    expect(row.findAll('[data-test=usage-ring]').every((r) => !r.classes('opacity-40'))).toBe(true)
    w!.unmount()

    // Only 5h and 7d: two windows, no empty third.
    const two: Quota = { groups: [{ ...CLAUDE.groups[0]!, windows: CLAUDE.groups[0]!.windows.slice(0, 2) }] }
    await mountSidebar([sessionOf('S1')], [quotaOf('A1', two)])
    expect(rowOf('A1').findAll('[data-test=usage-window]')).toHaveLength(2)
  })

  it('an agy row', async () => {
    at(NOW)
    const job = sessionOf('S2', { agentId: 'A2', agentName: 'job' })
    await mountSidebar([job], [quotaOf('A2', AGY)])
    const lines = rowOf('A2').findAll('[data-test=usage-line]')
    expect(lines).toHaveLength(2)
    const labels = lines.map((l) => l.get('[data-test=usage-group-label]'))
    expect(labels.map((l) => l.text())).toEqual(['Gemini', 'Claude/GPT'])
    expect(labels.map((l) => l.attributes('data-tip'))).toEqual([GEMINI.title, THIRD.title])
    expect(textsIn(lines[0]!, 'usage-window-label')).toEqual(['5h', '7d'])
    expect(textsIn(lines[0]!, 'usage-percent')).toEqual(['0%', '5%'])
    expect(textsIn(lines[1]!, 'usage-window-label')).toEqual(['5h', '7d'])
    expect(textsIn(lines[1]!, 'usage-percent')).toEqual(['0%', '0%'])
    expect(textsIn(lines[1]!, 'usage-reset')).toEqual(['—', '—'])
    w!.unmount()

    await mountSidebar([job], [quotaOf('A2', { groups: [GEMINI] })])
    expect(rowOf('A2').findAll('[data-test=usage-line]')).toHaveLength(1)
    w!.unmount()

    await mountSidebar([job], [quotaOf('A2', { groups: [] })])
    expect(rowOf('A2').findAll('[data-test=usage-line]')).toHaveLength(0)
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
      [[quotaOf('A1', null, { kind: 'unavailable', message: 'rate limited' })], 'Unavailable', 'rate limited'],
      [[quotaOf('A1', null, { kind: 'stale' })], 'Unavailable', 'updates when this account runs again'],
    ]
    for (const [quotas, text, tip] of cases) {
      await mountSidebar([sessionOf('S1')], quotas)
      expect(short().text(), text).toBe(text)
      expect(short().attributes('data-tip'), text).toBe(tip)
      expect(short().classes()).toContain('text-rail-faint')
      expect(rowOf('A1').findAll('[data-test=usage-window]')).toHaveLength(0)
      w!.unmount()
    }
  })

  it('failed reads fade the rings', async () => {
    at(NOW)
    const U = NOW - 1200
    await mountSidebar(
      [sessionOf('S1')],
      [quotaOf('A1', CLAUDE, { kind: 'unavailable', message: 'rate limited' }, U)],
    )
    expect(textsIn(rowOf('A1'), 'usage-percent')).toEqual(['20%', '86%', '0%'])
    const rings = rowOf('A1').findAll('[data-test=usage-ring]')
    expect(rings).toHaveLength(3)
    expect(rings.every((r) => r.classes('opacity-40'))).toBe(true)
    for (const win of rowOf('A1').findAll('[data-test=usage-window]')) {
      expect(win.attributes('data-tip')).toContain(`Updated ${formatClock(U)}`)
      expect(win.attributes('data-tip')).toContain('rate limited')
    }
    expect(windowOf('A1', '5h').attributes('data-tip')).toBe(
      `${formatClock(1796979600)} · Updated ${formatClock(U)} · rate limited`,
    )

    usageState.quotas = { A1: quotaOf('A1', CLAUDE, { kind: 'stale' }, U) }
    await nextTick()
    expect(windowOf('A1', '5h').attributes('data-tip')).toContain('updates when this account runs again')

    usageState.quotas = { A1: quotaOf('A1', CLAUDE, { kind: 'not_signed_in', hint: 'Run claude to sign in' }, U) }
    await nextTick()
    expect(windowOf('A1', '5h').attributes('data-tip')).toContain('Run claude to sign in')
    expect(windowOf('A1', '5h').attributes('data-tip')).not.toContain('Not signed in')

    usageState.quotas = { A1: quotaOf('A1', CLAUDE, null, U) }
    await nextTick()
    expect(rowOf('A1').findAll('[data-test=usage-ring]').some((r) => r.classes('opacity-40'))).toBe(false)
    expect(windowOf('A1', '5h').attributes('data-tip')).toBe(formatClock(1796979600))
  })

  it('countdowns tick', async () => {
    at(NOW)
    const soon: Quota = {
      groups: [
        { id: 'main', label: null, title: null, windows: [{ id: '5h', label: '5h', usedBp: 9800, resetsAt: NOW + 61 }] },
      ],
    }
    await mountSidebar([sessionOf('S1')], [quotaOf('A1', soon)])
    const win = () => windowOf('A1', '5h')
    expect(win().get('[data-test=usage-reset]').text()).toBe('1m')
    expect(win().get('[data-test=usage-percent]').text()).toBe('98%')
    expect(win().classes()).toContain('text-error')

    vi.advanceTimersByTime(2000)
    await nextTick()
    expect(win().get('[data-test=usage-reset]').text()).toBe('<1m')

    vi.advanceTimersByTime(60_000)
    await nextTick()
    expect(win().get('[data-test=usage-reset]').text()).toBe('—')
    expect(win().get('[data-test=usage-percent]').text()).toBe('0%')
    expect(win().classes()).not.toContain('text-error')
    expect(win().classes()).not.toContain('text-caution')
    expect(win().get('[data-test=usage-ring]').classes()).not.toContain('text-error')
    expect(win().attributes('data-tip')).toBeUndefined()
  })

  it('tips', async () => {
    at(NOW)
    const job = sessionOf('S2', { agentId: 'A2', agentName: 'job' })
    await mountSidebar([sessionOf('S1'), job], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    expect(windowOf('A1', '5h').attributes('data-tip')).toBe(formatClock(1796979600))
    expect(windowOf('A1', '7d').attributes('data-tip')).toBe(formatClock(1797109200))
    // No reset: no hover.
    const third = rowOf('A2').findAll('[data-test=usage-line]')[1]!
    expect(third.findAll('[data-test=usage-window]').map((x) => x.attributes('data-tip'))).toEqual([
      undefined,
      undefined,
    ])
    expect(rowOf('A1').get('[data-test=usage-name]').attributes('data-tip')).toBe('work')
    expect(rowOf('A1').get('[data-test=usage-name]').classes()).toContain('truncate')
    // Claude's kind first, then the other.
    expect(w!.findAll('[data-test=usage-row]').map((r) => r.attributes('data-agent'))).toEqual(['A1', 'A2'])
  })

  it('an agent with no conversation left forgets its quota', async () => {
    at(NOW)
    const job = sessionOf('S2', { agentId: 'A2', agentName: 'job' })
    await mountSidebar([sessionOf('S1'), job], [quotaOf('A1', CLAUDE), quotaOf('A2', AGY)])
    sessionsState.sessions = [sessionOf('S1')]
    await nextTick()
    expect(w!.findAll('[data-test=usage-row]')).toHaveLength(1)
    expect(Object.keys(usageState.quotas)).toEqual(['A1'])
    // While the list loads, nothing is forgotten.
    sessionsState.sessions = null
    await nextTick()
    expect(Object.keys(usageState.quotas)).toEqual(['A1'])
    expect(panel().exists()).toBe(false)
  })
})
