// An agent held back before it spends extra usage (PRD-58): what the notice says, when it goes,
// and letting the agent go on. It is the same in the usage panel and above the composer.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import ExtraUsageNotice from '../src/components/ui/ExtraUsageNotice.vue'
import type { AgentQuota } from '../src/api'
import { formatClock, usageState } from '../src/usage'
import { answer, calls, error, useFakeCore } from './harness'

useFakeCore()

const NOW = 1796968800
const UNTIL = NOW + 3600
let w: VueWrapper | undefined

afterEach(() => {
  w?.unmount()
  w = undefined
  vi.useRealTimers()
})

const quotaOf = (agentId: string, paused?: AgentQuota['paused']): AgentQuota => ({
  agentId,
  quota: null,
  updatedAt: NOW,
  error: null,
  ...(paused ? { paused } : {}),
})

function show(quotas: Record<string, AgentQuota[]>) {
  vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'], now: NOW * 1000 })
  usageState.quotas = Object.fromEntries(
    Object.entries(quotas).map(([m, list]) => [m, Object.fromEntries(list.map((q) => [q.agentId, q]))]),
  )
  const agents = Object.entries(quotas).flatMap(([machine, list]) =>
    list.map((q) => ({ machine, agentId: q.agentId })),
  )
  w = mount(ExtraUsageNotice, { props: { agents } })
  return w
}

const text = () => w!.get('[data-test=extra-usage-text]').text()
const shown = () => w!.find('[data-test=extra-usage]').exists()

describe('extra usage', () => {
  it('says nothing while the agent is not held back', () => {
    show({ local: [quotaOf('A1')] })
    expect(shown()).toBe(false)
  })

  it('says until when, and goes once the plan has reset', async () => {
    show({ local: [quotaOf('A1', { until: UNTIL, spending: false })] })
    expect(text()).toBe(
      `Stopped before using extra usage, which costs money. The plan resets ${formatClock(UNTIL)}.`,
    )
    await vi.advanceTimersByTimeAsync(3600_000)
    expect(shown()).toBe(false)
  })

  it('says when it had begun to spend', () => {
    show({ local: [quotaOf('A1', { until: UNTIL, spending: true })] })
    expect(text()).toContain('it began to use extra usage')
  })

  it('lets every agent held back go on, and says why one could not', async () => {
    show({
      local: [quotaOf('A1', { until: UNTIL, spending: false })],
      m1: [quotaOf('B1', { until: UNTIL, spending: false }), quotaOf('B2')],
    })
    answer('POST /api/quotas/A1/allow-extra', { status: 204 })
    answer('POST /api/machines/m1/api/quotas/B1/allow-extra', error(409, 'X', 'Not now.'))
    await w!.get('[data-test=extra-usage-allow]').trigger('click')
    await flushPromises()
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
      'POST /api/quotas/A1/allow-extra',
      'POST /api/machines/m1/api/quotas/B1/allow-extra',
    ])
    expect(w!.get('[data-test=extra-usage-error]').text()).toBe('Not now.')
  })
})
