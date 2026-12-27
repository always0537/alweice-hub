// The "i" that tells more about something: what opens and closes it, and where the focus is.
import { mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, nextTick } from 'vue'
import InfoTip from '../src/components/ui/InfoTip.vue'
import Modal from '../src/components/ui/Modal.vue'
import './harness'

const closed = vi.fn()
let wrapper: VueWrapper

/** Two of them in a dialog, the first with a link in it. */
const Page = defineComponent({
  setup: () => () =>
    h(Modal, { title: 'Settings', onClose: closed }, () => [
      h('input', { id: 'field' }),
      h(InfoTip, { label: 'About jira' }, () => [h('p', 'Reads tickets.'), h('button', 'A link')]),
      h(InfoTip, { label: 'About docs' }, () => h('p', 'Writes them.')),
    ]),
})

beforeEach(() => {
  vi.useFakeTimers()
  closed.mockClear()
  wrapper = mount(Page, { attachTo: document.body })
})
afterEach(() => {
  wrapper.unmount()
  vi.useRealTimers()
})

const button = (i = 0) => wrapper.findAll<HTMLElement>('[data-test=info-tip]')[i]!
const panel = (i = 0) => wrapper.findAll<HTMLElement>('[data-test=info-panel]')[i]!
/** By what the browser would show, and by what the button says: they never differ. */
function isOpen(i = 0) {
  const shown = panel(i).element.dataset.shownPopover !== undefined
  expect(button(i).attributes('aria-expanded')).toBe(String(shown))
  return shown
}
const pointer = (el: ReturnType<typeof button>, type: string, pointerType = 'mouse') =>
  el.trigger(type, { pointerType })
async function wait() {
  vi.advanceTimersByTime(1000)
  await nextTick()
}
async function escape(on: Element) {
  const key = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
  on.dispatchEvent(key)
  await nextTick()
  return key.defaultPrevented
}

it('has a name, and says what it opens', () => {
  expect(button().attributes('aria-label')).toBe('About jira')
  expect(button().attributes('aria-controls')).toBe(panel().attributes('id'))
  expect(isOpen()).toBe(false)
})

describe('a mouse', () => {
  it('opens it by being over it, and closes it once it left both', async () => {
    await pointer(button(), 'pointerenter')
    expect(isOpen()).toBe(true)
    await pointer(button(), 'pointerleave')
    await pointer(panel(), 'pointerenter')
    await wait()
    expect(isOpen()).toBe(true)
    await pointer(panel(), 'pointerleave')
    await pointer(button(), 'pointerenter')
    await wait()
    expect(isOpen()).toBe(true)
    await pointer(button(), 'pointerleave')
    await wait()
    expect(isOpen()).toBe(false)
  })

  it('does not take the focus from where it is', async () => {
    const field = wrapper.get<HTMLElement>('#field').element
    field.focus()
    await pointer(button(), 'pointerenter')
    await nextTick()
    expect(document.activeElement).toBe(field)
  })

  it('keeps it open with a press, until the next one', async () => {
    await pointer(button(), 'pointerenter')
    await button().trigger('click')
    await pointer(button(), 'pointerleave')
    await wait()
    expect(isOpen()).toBe(true)
    await button().trigger('click')
    expect(isOpen()).toBe(false)
  })
})

it('a finger opens it with a tap, and closes it with one elsewhere', async () => {
  await pointer(button(), 'pointerenter', 'touch')
  expect(isOpen()).toBe(false)
  await button().trigger('click')
  await pointer(button(), 'pointerleave', 'touch')
  await wait()
  expect(isOpen()).toBe(true)
  await pointer(panel(), 'pointerdown', 'touch')
  expect(isOpen()).toBe(true)
  document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
  await nextTick()
  expect(isOpen()).toBe(false)
})

describe('the keyboard', () => {
  it('opens it, and goes on into it', async () => {
    button().element.focus()
    await button().trigger('click')
    expect(isOpen()).toBe(true)
    expect(document.activeElement).toBe(button().element)
    // The next one that takes the focus.
    expect(button().element.nextElementSibling).toBe(panel().element)
    panel().get('button').element.focus()
    await nextTick()
    expect(isOpen()).toBe(true)
    wrapper.get<HTMLElement>('#field').element.focus()
    await nextTick()
    expect(isOpen()).toBe(false)
  })

  it('closes only it with Escape, and is on the button then', async () => {
    button().element.focus()
    await button().trigger('click')
    const link = panel().get('button').element
    link.focus()
    expect(await escape(link)).toBe(true)
    expect(isOpen()).toBe(false)
    expect(document.activeElement).toBe(button().element)
    expect(closed).not.toHaveBeenCalled()
    // The next one is not its any more.
    expect(await escape(button().element)).toBe(false)
  })

  it('closes with Escape what the mouse opened, wherever the focus is', async () => {
    const field = wrapper.get<HTMLElement>('#field').element
    field.focus()
    await pointer(button(), 'pointerenter')
    expect(await escape(field)).toBe(true)
    expect(isOpen()).toBe(false)
    expect(document.activeElement).toBe(button().element)
  })
})

it('only one is open', async () => {
  await button(0).trigger('click')
  await pointer(button(1), 'pointerenter')
  expect([isOpen(0), isOpen(1)]).toEqual([false, true])
  await button(0).trigger('click')
  expect([isOpen(0), isOpen(1)]).toEqual([true, false])
})

/** Where the browser would say the first button is. */
const buttonAt = (top: number) =>
  vi.spyOn(button().element, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, top, 32, 32))

it('stays open when told late of a scroll from before it opened', async () => {
  buttonAt(300)
  await button().trigger('click')
  document.dispatchEvent(new Event('scroll'))
  await nextTick()
  expect(isOpen()).toBe(true)
  buttonAt(299)
  document.dispatchEvent(new Event('scroll'))
  await nextTick()
  expect(isOpen()).toBe(false)
})

it('closes when the page scrolls or gets another size, not when it scrolls itself', async () => {
  buttonAt(300)
  await button().trigger('click')
  buttonAt(200)
  panel().element.dispatchEvent(new Event('scroll'))
  expect(isOpen()).toBe(true)
  document.dispatchEvent(new Event('scroll'))
  await nextTick()
  expect(isOpen()).toBe(false)
  await button().trigger('click')
  window.dispatchEvent(new Event('resize'))
  await nextTick()
  expect(isOpen()).toBe(false)
})
