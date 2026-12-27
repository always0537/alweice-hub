// The dialog every other one is made of (PRD-65): Escape asked first, a bare one, and keeping above a
// phone's keyboard.
import './harness'
import { mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, nextTick, ref } from 'vue'
import Modal from '../src/components/ui/Modal.vue'

let w: VueWrapper | undefined
afterEach(() => {
  w?.unmount()
  w = undefined
  delete (window as { visualViewport?: unknown }).visualViewport
})

type Props = InstanceType<typeof Modal>['$props']
const show = (props: Partial<Props> = {}, inside: () => unknown = () => h('input')) =>
  (w = mount(Modal, {
    props: { title: 'Settings', ...props },
    slots: { default: inside },
    attachTo: document.body,
  }))
const dialog = () => w!.get('dialog').element as HTMLDialogElement

describe('Escape', () => {
  /** Presses it in the field; the browser asks to close the dialog unless it was stopped. */
  async function escape(init: KeyboardEventInit = {}, stoppedBefore = false) {
    const e = new KeyboardEvent('keydown', {
      key: 'Escape',
      bubbles: true,
      cancelable: true,
      ...init,
    })
    if (stoppedBefore) e.preventDefault()
    w!.get('input').element.dispatchEvent(e)
    if (!e.defaultPrevented) dialog().dispatchEvent(new Event('cancel', { cancelable: true }))
    await nextTick()
    return e.defaultPrevented
  }

  it('is stopped as long as it is used for something else (V1)', async () => {
    const onEscape = vi.fn(() => true)
    show({ onEscape })
    expect([await escape(), await escape()]).toEqual([true, true])
    expect(onEscape).toHaveBeenCalledTimes(2)
    expect(w!.emitted('close')).toBeUndefined()

    onEscape.mockReturnValue(false)
    expect(await escape()).toBe(false)
    expect(w!.emitted('close')).toHaveLength(1)
  })

  it('closes when nobody asked for it (V1)', async () => {
    show()
    expect(await escape()).toBe(false)
    expect(w!.emitted('close')).toHaveLength(1)
  })

  it('is not asked about while an input method composes, or once it was stopped (V1)', () => {
    const onEscape = vi.fn(() => true)
    show({ onEscape })
    const press = (init: KeyboardEventInit) => {
      const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
      return { e, send: () => w!.get('input').element.dispatchEvent(e) }
    }
    const composing = press({ key: 'Escape', isComposing: true })
    composing.send()
    expect(composing.e.defaultPrevented).toBe(false)
    const stopped = press({ key: 'Escape' })
    w!.get('input').element.addEventListener('keydown', (e) => e.preventDefault())
    stopped.send()
    press({ key: 'a' }).send()
    expect(onEscape).not.toHaveBeenCalled()
  })

  it('a Back that is no key is asked about too', async () => {
    const onEscape = vi.fn(() => true)
    show({ onEscape })
    dialog().dispatchEvent(new Event('cancel', { cancelable: true }))
    expect(w!.emitted('close')).toBeUndefined()
  })
})

it('bare, it has no row for its title but keeps its name and what is in it (V2)', async () => {
  let made = 0
  const Inside = defineComponent({
    setup() {
      made++
      const n = ref(0)
      return () => h('button', { 'data-test': 'inside', onClick: () => n.value++ }, String(n.value))
    },
  })
  const wrapper = show({ panes: true }, () => h(Inside))
  await wrapper.get('[data-test=inside]').trigger('click')
  const el = wrapper.get('[data-test=inside]').element
  const nameOf = () =>
    dialog().getAttribute('aria-label') ??
    document.getElementById(dialog().getAttribute('aria-labelledby')!)!.textContent

  for (const bare of [true, false]) {
    await wrapper.setProps({ bare })
    expect(wrapper.find('header').exists()).toBe(!bare)
    expect(nameOf()).toBe('Settings')
    expect(wrapper.get('[data-test=inside]').element).toBe(el)
    expect(wrapper.get('[data-test=inside]').text()).toBe('1')
    expect(made).toBe(1)
    expect(() => (wrapper.vm as unknown as { focusClose(): void }).focusClose()).not.toThrow()
  }
})

describe("a phone's keyboard", () => {
  function fakeViewport() {
    const all = { height: window.innerHeight, offsetTop: 0, scale: 1 }
    const viewport = Object.assign(new EventTarget(), all)
    Object.defineProperty(window, 'visualViewport', { configurable: true, value: viewport })
    return (event: 'resize' | 'scroll', over: Partial<typeof all>) => {
      Object.assign(viewport, all, over)
      viewport.dispatchEvent(new Event(event))
    }
  }
  const styleOf = () => {
    const { top, bottom, marginTop, marginBottom, height, maxHeight } = dialog().style
    return { top, bottom, marginTop, marginBottom, height, maxHeight }
  }
  const NONE = { top: '', bottom: '', marginTop: '', marginBottom: '', height: '', maxHeight: '' }

  it.each<[string, Partial<Props>, string]>([
    ['panes', { panes: true }, '300px'],
    ['bare', { bare: true }, '300px'],
    ['any other', {}, ''],
  ])('%s: it keeps to what is still seen (V3)', (_, props, height) => {
    const change = fakeViewport()
    show(props)
    expect(styleOf()).toEqual(NONE)

    change('resize', { height: 300 })
    const above = { bottom: 'auto', marginTop: '0px', marginBottom: '0px', height, maxHeight: '300px' }
    expect(styleOf()).toEqual({ ...above, top: '0px' })
    change('scroll', { height: 300, offsetTop: 40 })
    expect(styleOf()).toEqual({ ...above, top: '40px' })

    change('resize', {})
    expect(styleOf()).toEqual(NONE)
  })

  it('is not what zooming in with two fingers is, nor a fraction of a pixel (V3)', () => {
    const change = fakeViewport()
    show({ panes: true })
    change('resize', { height: 300, scale: 2 })
    expect(styleOf()).toEqual(NONE)
    change('resize', { height: window.innerHeight - 0.4 })
    expect(styleOf()).toEqual(NONE)
  })

  it('open already, the dialog starts above it; gone, it listens no more (V3)', () => {
    const change = fakeViewport()
    change('resize', { height: 300 })
    show({ panes: true })
    expect(styleOf().height).toBe('300px')
    const el = dialog()
    w!.unmount()
    w = undefined
    change('resize', {})
    expect(el.style.height).toBe('300px')
  })

  it('the dialog has moved before what is in it hears of it (V3)', () => {
    const change = fakeViewport()
    let seen = ''
    const Inside = defineComponent({
      setup() {
        window.visualViewport!.addEventListener('resize', () => (seen = dialog().style.height))
        return () => h('input')
      },
    })
    show({ panes: true }, () => h(Inside))
    change('resize', { height: 300 })
    expect(seen).toBe('300px')
  })
})
