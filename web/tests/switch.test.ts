import './harness'
import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import Switch from '../src/components/ui/Switch.vue'

let w: VueWrapper
afterEach(() => w.unmount())

function show(props: { on: boolean; disabled?: boolean; busy?: boolean }) {
  w = mount(Switch, { props: { label: 'Claude', ...props }, attachTo: document.body })
  return w.get('button')
}

describe('Switch', () => {
  it('says what it is, and whether it is on', async () => {
    const button = show({ on: true })
    expect(button.attributes('role')).toBe('switch')
    expect(button.attributes('aria-label')).toBe('Claude')
    expect(button.attributes('aria-checked')).toBe('true')
    expect(button.attributes('aria-busy')).toBeUndefined()
    await w.setProps({ on: false })
    expect(button.attributes('aria-checked')).toBe('false')
  })

  it.each([
    [true, false],
    [false, true],
  ])('pressed while %s it asks for %s and stays as it is', async (on, asked) => {
    const button = show({ on })
    await button.trigger('click')
    expect(w.emitted('change')).toEqual([[asked]])
    expect(button.attributes('aria-checked')).toBe(String(on))
  })

  it('disabled it takes no press', async () => {
    const button = show({ on: true, disabled: true })
    expect((button.element as HTMLButtonElement).disabled).toBe(true)
    button.element.click()
    expect(w.emitted('change')).toBeUndefined()
  })

  it('busy it takes no press and keeps the focus', async () => {
    const button = show({ on: false })
    button.element.focus()
    await w.setProps({ busy: true })
    expect(button.attributes('aria-busy')).toBe('true')
    expect(button.attributes('aria-disabled')).toBe('true')
    await button.trigger('click')
    expect(w.emitted('change')).toBeUndefined()
    expect(document.activeElement).toBe(button.element)
  })
})
