// The menu of a tab (PRD-42 decision 14), in the whole app: how it is asked for, used and closed,
// what it has in each kind of window, and what it does when the browser does not go along.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { groupRecords } from '../src/windows/records'
import { layout, takeTab, tabKey } from '../src/workspace/tabs'
import { settle, useFakeCore } from './harness'
import { all, buttonOf, click, conversation, part, useSplitApp } from './split-helpers'
import { G, ID, inWindow, open, othersAnswer, saidOf, useWindowApp, wait } from './window-app-helpers'

useFakeCore()
useSplitApp()
useWindowApp()

const S1 = conversation('S1')
const S2 = conversation('S2')
/** The app in window `id` of the group, S1 and S2 in one part each. */
const openIn = (id: string) => inWindow(id, part('a1', S1), part('a2', S2))

const menu = () => {
  const el = all('tab-menu')[0]!
  return el.dataset.open === 'true' ? el : null
}
const items = () => [...menu()!.querySelectorAll<HTMLElement>('[role=menuitem]')]
const labels = () => items().map((b) => b.textContent!.trim())
async function rightClick(el: HTMLElement, clientX = 300, clientY = 60) {
  el.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 2 }))
  el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX, clientY }))
  await settle()
}
async function key(el: Element, init: KeyboardEventInit) {
  const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
  el.dispatchEvent(e)
  await settle()
  return e
}

describe('in the main window (V16)', () => {
  beforeEach(() => openIn('main'))

  it('a right click opens it where the pointer is, with one item', async () => {
    await rightClick(buttonOf(S2))
    expect(labels()).toEqual(['Move to new window'])
    expect(menu()!.style).toMatchObject({ left: '300px', top: '60px' })
    expect(document.activeElement).toBe(items()[0])
  })

  it.each([
    ['the menu key', { key: 'ContextMenu' }],
    ['Shift+F10', { key: 'F10', shiftKey: true }],
  ])('%s opens it, Esc closes it and the tab has the focus again', async (_, init) => {
    buttonOf(S2).focus()
    await key(buttonOf(S2), init)
    expect(labels()).toEqual(['Move to new window'])
    // On some systems the browser asks for a menu as the key goes up, by then in this one.
    const own = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    items()[0]!.dispatchEvent(own)
    expect(own.defaultPrevented).toBe(true)
    await key(items()[0]!, { key: 'Escape' })
    expect(menu()).toBeNull()
    expect(document.activeElement).toBe(buttonOf(S2))
    expect(open).not.toHaveBeenCalled()
  })

  it('a press elsewhere closes it, one on its tab too', async () => {
    for (const el of [all('chat-input')[0]!, buttonOf(S2)]) {
      await rightClick(buttonOf(S2))
      expect(menu()).not.toBeNull()
      el.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
      await nextTick()
      expect(menu()).toBeNull()
    }
  })

  it('at the edge of the window it stays inside', async () => {
    await rightClick(buttonOf(S2), window.innerWidth - 1, window.innerHeight - 1)
    const { left, top, width } = menu()!.style
    expect(Number.parseFloat(left) + Number.parseFloat(width)).toBe(window.innerWidth - 8)
    expect(Number.parseFloat(top)).toBeLessThan(window.innerHeight - 8 - 32)
  })

  it('asked for on another tab, it is that one gets moved', async () => {
    await rightClick(buttonOf(S2))
    buttonOf(S1).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))
    await settle()
    await click(items()[0]!)
    expect([...groupRecords().values()].map((r) => r.want?.key)).toContain(tabKey(S1))
  })

  it('goes with its tab', async () => {
    await rightClick(buttonOf(S2))
    takeTab(tabKey(S2))
    await settle()
    expect(menu()).toBeNull()
  })

  it('Move to new window opens one in the click itself, to ask for the tab', async () => {
    const before = layout.value.root
    await rightClick(buttonOf(S2))
    items()[0]!.click()
    expect(open).toHaveBeenCalledTimes(1)
    await settle()
    expect(menu()).toBeNull()
    const id = (open.mock.calls[0]![1] as string).split('.')[2]!
    expect(groupRecords().get(id)!.want).toMatchObject({ from: 'main', key: tabKey(S2), tab: S2 })
    expect(layout.value.root).toBe(before)
  })

  it('blocked: the tab stays, and it says so (V18)', async () => {
    open.mockReturnValue(null)
    const before = layout.value.root
    await rightClick(buttonOf(S2))
    await click(items()[0]!)
    expect(all('toast')[0]!.textContent!.trim()).toBe(
      'Your browser blocked the new window. Allow pop-ups for this site, then try again.',
    )
    expect(layout.value.root).toBe(before)
  })
})

describe('in a detached window', () => {
  const taken = () => saidOf('take')
  /** Picks Move to main window for S2. */
  async function toMain() {
    await rightClick(buttonOf(S2))
    await click(items()[1]!)
    // The main window is asked whether it is there, twice at most.
    await wait(200)
    await wait(200)
  }

  it('has two items, gone through with the arrows (V17)', async () => {
    await openIn(ID)
    await rightClick(buttonOf(S2))
    expect(labels()).toEqual(['Move to new window', 'Move to main window'])
    const [first, second] = items()
    for (const [press, at] of [
      ['ArrowDown', second],
      ['ArrowDown', first],
      ['ArrowUp', second],
      ['Home', first],
      ['End', second],
    ] as const) {
      await key(document.activeElement!, { key: press })
      expect(document.activeElement).toBe(at)
    }
  })

  it('Move to main window brings it to the front, and tells it to ask (V17)', async () => {
    await openIn(ID)
    othersAnswer()
    const focus = vi.fn()
    open.mockReturnValue({ location: { href: 'http://hub/' }, focus })
    await toMain()
    expect(open.mock.calls).toEqual([['', `alweice.${G}.main`]])
    expect(focus).toHaveBeenCalledTimes(1)
    expect(taken()).toEqual([{ v: 1, type: 'take', group: G, to: 'main', from: ID, key: tabKey(S2) }])
  })

  it.each([
    ['answers: it is told all the same', true, 1],
    ['does not: nothing is said, and the tab stays', false, 0],
  ])('a main window that is not found by its name and %s (V28)', async (_, answers, times) => {
    await openIn(ID)
    if (answers) othersAnswer()
    const before = layout.value.root
    await toMain()
    expect(taken()).toHaveLength(times)
    expect(layout.value.root).toBe(before)
  })
})
