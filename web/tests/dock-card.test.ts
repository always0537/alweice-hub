// The frame of the cards above the composer: its test ids, the title, the button that opens and
// closes it, and the list shown only while open.
import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import DockCard from '../src/components/conversation/DockCard.vue'
import './harness'

function cardOf(open: boolean) {
  return mount(DockCard, {
    props: { testId: 'x', icon: 'list', showLabel: 'Show', hideLabel: 'Hide', open },
    slots: { title: 'T', default: '<p data-test="l">L</p>' },
  })
}

describe('DockCard', () => {
  it('closed, it shows the title and a button to open it', async () => {
    const card = cardOf(false)
    expect(card.attributes('data-test')).toBe('x')
    expect(card.get('[data-test=x-title]').text()).toBe('T')
    const toggle = card.get('[data-test=x-toggle]')
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(toggle.attributes('aria-label')).toBe('Show')
    expect(toggle.attributes('data-tip')).toBe('Show')
    expect(card.find('[data-test=l]').exists()).toBe(false)
    expect(card.text()).not.toContain('L')

    await toggle.trigger('click')
    expect(card.emitted('update:open')).toEqual([[true]])
  })

  it('open, it shows the list and a button to close it', async () => {
    const card = cardOf(true)
    expect(card.get('[data-test=l]').text()).toBe('L')
    const toggle = card.get('[data-test=x-toggle]')
    expect(toggle.attributes('aria-expanded')).toBe('true')
    expect(toggle.attributes('aria-label')).toBe('Hide')
    expect(toggle.attributes('data-tip')).toBe('Hide')

    await toggle.trigger('click')
    expect(card.emitted('update:open')).toEqual([[false]])
  })
})
