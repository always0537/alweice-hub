// The agent's thinking as one folded row (PRD-12): its label, opening and closing, and its text
// shown as plain text.
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import ThinkingRow from '../src/components/conversation/ThinkingRow.vue'

describe('ThinkingRow', () => {
  it('thinking row folds and unfolds', async () => {
    const text = 'Let me check\nthe config.'
    const row = mount(ThinkingRow, { props: { text, streaming: false } })
    const toggle = row.find('[data-test=thinking-toggle]')
    expect(toggle.element.tagName).toBe('BUTTON')
    expect(toggle.attributes('type')).toBe('button')
    expect(toggle.text()).toBe('Thinking')
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(toggle.attributes('aria-label')).toBe('Show thinking')
    expect(row.find('[data-test=thinking-text]').exists()).toBe(false)

    await toggle.trigger('click')
    const shown = row.find('[data-test=thinking-text]')
    expect(shown.exists()).toBe(true)
    expect(shown.element.textContent).toBe(text)
    expect(toggle.attributes('aria-expanded')).toBe('true')
    expect(toggle.attributes('aria-label')).toBe('Hide thinking')

    await toggle.trigger('click')
    expect(row.find('[data-test=thinking-text]').exists()).toBe(false)
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(toggle.attributes('aria-label')).toBe('Show thinking')

    // Still coming: the other label, folded all the same.
    const coming = mount(ThinkingRow, { props: { text, streaming: true } })
    const comingToggle = coming.find('[data-test=thinking-toggle]')
    expect(comingToggle.text()).toBe('Thinking…')
    expect(comingToggle.attributes('aria-expanded')).toBe('false')
    expect(coming.find('[data-test=thinking-text]').exists()).toBe(false)
  })

  it('thinking is plain text', async () => {
    const text = '<b>x</b> **y**'
    const row = mount(ThinkingRow, { props: { text, streaming: false } })
    await row.find('[data-test=thinking-toggle]').trigger('click')
    const shown = row.find('[data-test=thinking-text]')
    expect(shown.element.textContent).toBe(text)
    expect(shown.find('b').exists()).toBe(false)
    expect(shown.find('strong').exists()).toBe(false)
    expect(shown.element.children).toHaveLength(0)
  })
})
