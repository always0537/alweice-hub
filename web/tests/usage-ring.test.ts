// The usage ring on its own: the arc, the color and the fade from basis points.
import './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import UsageRing from '../src/components/ui/UsageRing.vue'

let ring: VueWrapper | undefined
afterEach(() => {
  ring?.unmount()
  ring = undefined
})

function mountRing(props: { bp: number; faded?: boolean }) {
  ring?.unmount()
  ring = mount(UsageRing, { props, attachTo: document.body })
  return ring
}

const svg = () => ring!.find('svg')
const dash = () => ring!.find('[data-test=usage-ring-arc]').attributes('stroke-dasharray')

describe('usage ring', () => {
  it('the ring draws basis points', () => {
    mountRing({ bp: 2310 })
    expect(dash()).toBe('23.1 100')
    expect(svg().attributes('aria-hidden')).toBe('true')
    expect(svg().classes()).not.toContain('opacity-40')

    mountRing({ bp: 10350 })
    expect(dash()).toBe('100 100')
    mountRing({ bp: 0 })
    expect(dash()).toBe('0 100')

    mountRing({ bp: 8000 })
    expect(svg().classes()).toContain('text-caution')
    expect(svg().classes()).not.toContain('text-error')
    mountRing({ bp: 9500 })
    expect(svg().classes()).toContain('text-error')
    expect(svg().classes()).not.toContain('text-caution')
    mountRing({ bp: 7999 })
    expect(svg().classes()).not.toContain('text-caution')
    expect(svg().classes()).not.toContain('text-error')

    mountRing({ bp: 2310, faded: true })
    expect(svg().classes()).toContain('opacity-40')
  })
})
