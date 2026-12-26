import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import ToggleChip from '../src/components/ui/ToggleChip.vue'

it.each([
  { on: false, busy: false, marks: ['chip-empty'] },
  { on: true, busy: false, marks: ['chip-check'] },
  { on: false, busy: true, marks: ['chip-busy'] },
  { on: true, busy: true, marks: ['chip-check', 'chip-busy'] },
])('shows its state: on $on, busy $busy', ({ on, busy, marks }) => {
  const chip = mount(ToggleChip, { props: { on, busy, label: 'agent-A1' } })
  expect(chip.attributes()).toMatchObject({
    role: 'switch',
    'aria-label': 'agent-A1',
    'aria-checked': String(on),
  })
  expect(chip.text()).toBe('agent-A1')
  expect(chip.attributes('aria-busy')).toBe(busy ? 'true' : undefined)
  const shown = chip.findAll('[data-test]')
  expect(shown.map((mark) => mark.attributes('data-test'))).toEqual(marks)
  for (const mark of shown) expect(mark.element.closest('[aria-hidden=true]')).not.toBeNull()
})
