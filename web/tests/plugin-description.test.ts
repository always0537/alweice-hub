// A plugin's description in the Project plugins dialog: two lines of it, and the rest on request.
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import PluginDescription from '../src/components/dialogs/PluginDescription.vue'
import { textLines } from '../src/textLines'
import './harness'

/** How many characters fit on a line: jsdom has no layout. */
let perLine: number
let resized: (() => void)[]
let wrapper: VueWrapper

beforeEach(() => {
  perLine = 100
  resized = []
  vi.spyOn(textLines, 'isOver').mockImplementation(
    (el, lines) => el.textContent!.trim().length > lines * perLine,
  )
  const observer = class {
    constructor(report: () => void) {
      resized.push(report)
    }
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', observer)
})
afterEach(() => {
  wrapper.unmount()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function show(text: string) {
  wrapper = mount(PluginDescription, { props: { text }, attachTo: document.body })
  await flushPromises()
}
async function fit(characters: number) {
  perLine = characters
  for (const report of resized) report()
  await flushPromises()
}
const long = `${'word '.repeat(339)}last.`
const more = () => wrapper.find<HTMLElement>('[data-test=plugin-more]')
const isCut = () => wrapper.get('[data-test=plugin-description]').classes('line-clamp-2')

it('shows two lines of it, and the rest on request', async () => {
  await show(long)
  const button = more().element
  button.focus()
  for (const [text, isOpen] of [
    ['Show more', false],
    ['Show less', true],
    ['Show more', false],
  ] as const) {
    expect(more().text()).toBe(text)
    expect(more().attributes('aria-expanded')).toBe(String(isOpen))
    expect(isCut()).toBe(!isOpen)
    expect(document.activeElement).toBe(button)
    await more().trigger('click')
  }
})

it.each(['x'.repeat(200), 'short'])('has no button when it fits', async (text) => {
  await show(text)
  expect(more().exists()).toBe(false)
})

it.each([true, false])('stays as it is when the text is another: open %s', async (isOpen) => {
  await show(long)
  if (isOpen) await more().trigger('click')
  await wrapper.setProps({ text: `${long} New.` })
  await flushPromises()
  expect(isCut()).toBe(!isOpen)
  await wrapper.setProps({ text: 'short' })
  await flushPromises()
  expect(more().exists()).toBe(false)
})

it('is measured again when the width changes', async () => {
  await show('x'.repeat(150))
  expect(more().exists()).toBe(false)
  await fit(50)
  expect(more().text()).toBe('Show more')
  await more().trigger('click')
  await fit(40)
  expect(more().text()).toBe('Show less')
  expect(isCut()).toBe(false)
  await fit(100)
  expect(more().exists()).toBe(false)
  await fit(50)
  expect(more().text()).toBe('Show less')
})
