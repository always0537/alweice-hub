import { sessionOf } from './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import type { ContextUsage } from '../src/api'
import ContextMeter from '../src/components/conversation/ContextMeter.vue'

let meter: VueWrapper | undefined
afterEach(() => {
  meter?.unmount()
  meter = undefined
})

function mountMeter(usage: ContextUsage | null) {
  meter = mount(ContextMeter, { props: { usage, session: sessionOf('S1') }, attachTo: document.body })
  return meter
}

const outer = () => meter!.find('[data-test=context-meter]')
const percent = () => meter!.find('[data-test=context-percent]')
const ringHolder = () => meter!.find('svg').element.parentElement!
const dash = () => meter!.find('[data-test=usage-ring-arc]').attributes('stroke-dasharray')!.split(' ')

describe('context meter', () => {
  it('the meter shows usage', () => {
    mountMeter({ used: 46210, size: 200000 })
    expect(outer().attributes('data-tip')).toBe('46k / 200k tokens')
    expect(outer().attributes('aria-label')).toBe('46k / 200k tokens')
    expect(outer().element.tagName).toBe('BUTTON')
    expect(outer().attributes('aria-haspopup')).toBe('dialog')
    expect(outer().attributes('aria-expanded')).toBe('false')
    expect(outer().attributes('data-find')).toBeUndefined()
    expect(percent().text()).toBe('Ctx 23%')
    for (const name of ['rounded-full', 'border', 'border-line', 'bg-sunken', 'text-muted']) {
      expect(outer().classes()).toContain(name)
    }
    expect(ringHolder().classList).toContain('text-accent')
    expect(ringHolder()).not.toBe(outer().element)
    expect(ringHolder().parentElement).toBe(outer().element)
    expect(parseFloat(dash()[0]!)).toBeCloseTo(23.1, 6)
    expect(dash()[1]).toBe('100')
    meter!.unmount()

    mountMeter({ used: 160000, size: 200000 })
    expect(percent().text()).toBe('Ctx 80%')
    expect(outer().classes()).toContain('text-caution')
    expect(outer().classes()).not.toContain('text-muted')
    expect(ringHolder().classList).not.toContain('text-accent')
    expect(meter!.find('svg').classes()).toContain('text-caution')
    meter!.unmount()

    mountMeter({ used: 190000, size: 200000 })
    expect(percent().text()).toBe('Ctx 95%')
    expect(outer().classes()).toContain('text-error')
    expect(ringHolder().classList).not.toContain('text-accent')
    expect(meter!.find('svg').classes()).toContain('text-error')
    meter!.unmount()

    mountMeter({ used: 206000, size: 200000 })
    expect(percent().text()).toBe('Ctx 103%')
    expect(outer().classes()).toContain('text-error')
    expect(dash()).toEqual(['100', '100'])
    meter!.unmount()

    mountMeter(null)
    expect(meter!.html()).not.toContain('context-meter')
    expect(meter!.html()).not.toContain('context-percent')
    expect(meter!.text()).toBe('')
    meter!.unmount()

    mountMeter({ used: 10, size: 0 })
    expect(outer().exists()).toBe(false)
  })
})
