// What the main window says when the browser did not let it open the detached windows again (PRD-42):
// the words, where they are, and that nothing on the page moves by more than their height.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { eventsState } from '../src/events'
import { me } from '../src/windows/me'
import { startRestore, stopRestore } from '../src/windows/restore'
import type { Tab } from '../src/workspace/tabs'
import { oneEmptyPart, withTab } from '../src/workspace/parts'
import { settle, useFakeCore } from './harness'
import { all, boxes, boxOf, conversation, part, resizeMain, useSplitApp } from './split-helpers'
import { G, ID, inWindow, open, OTHER, useWindowApp, wait } from './window-app-helpers'

useFakeCore()
useSplitApp()
useWindowApp()

const [S1, S2, S3, S4] = ['S1', 'S2', 'S3', 'S4'].map(conversation) as [Tab, Tab, Tab, Tab]
const keyOf = (id: string) => `alweice-hub-win.${G}.${id}`
const strips = () => all('blocked-windows')

beforeEach(() => open.mockImplementation(() => null))
afterEach(() => {
  stopRestore()
  eventsState.reconnecting = false
})

/** The page of window `id`, loaded with a detached window for each of `tabs` still to open. */
async function load(id: string, ...tabs: Tab[]) {
  await loadParts(id, ...tabs)
  await reopen()
}
async function reopen() {
  await startRestore()
  await wait(1000)
}
async function loadParts(id: string, ...tabs: Tab[]) {
  await inWindow(id, part('a1', S1), part('a2', S2))
  ;[ID, OTHER].forEach((id, i) => {
    const tab = tabs[i]
    if (!tab) return localStorage.removeItem(keyOf(id))
    const layout = withTab(oneEmptyPart('a1'), tab, 'a1', 0)
    localStorage.setItem(keyOf(id), JSON.stringify({ v: 1, layout, bounds: null, at: 1 }))
  })
}

describe('the message (V17)', () => {
  it('says how many windows, and how to allow them, and has no button', async () => {
    await load('main', S3, S4)
    expect(strips()).toHaveLength(1)
    const strip = strips()[0]!
    expect(strip.textContent!.trim()).toBe(
      'Your browser blocked 2 windows. Allow pop-ups for this site, then reload.',
    )
    expect(strip.getAttribute('role')).toBe('status')
    expect(strip.querySelector('button, a')).toBeNull()
  })

  it('of one window says so', async () => {
    await load('main', S3)
    expect(strips()[0]!.textContent!.trim()).toBe(
      'Your browser blocked 1 window. Allow pop-ups for this site, then reload.',
    )
  })

  it('is above the parts, below that the connection is lost', async () => {
    await load('main', S3)
    eventsState.reconnecting = true
    await settle()
    const [lost] = all('reconnecting')
    expect(lost!.nextElementSibling).toBe(strips()[0])
    const { DOCUMENT_POSITION_FOLLOWING: after } = Node
    expect(strips()[0]!.compareDocumentPosition(all('parts')[0]!) & after).toBeTruthy()
  })

  it('is not there when all of them opened, nor in a detached window', async () => {
    open.mockImplementation(() => ({ location: { href: 'about:blank', replace: vi.fn() } }))
    await load('main', S3)
    expect(open).toHaveBeenCalledTimes(1)
    expect(strips()).toHaveLength(0)
  })

  it('is not there in a detached window', async () => {
    await load('d'.repeat(32), S3)
    expect(me.value!.main).toBe(false)
    expect(strips()).toHaveLength(0)
  })
})

describe('as the message comes and goes (V18)', () => {
  const LONG = 1000
  const STRIP = 32
  const heightNow = () => 800 - strips().length * STRIP
  const tops = new WeakMap<Element, number>()
  const undo: (() => void)[] = []

  /** Conversations `LONG` px long, in parts as high as the message leaves them. */
  beforeEach(() => {
    const proto = HTMLElement.prototype
    const define = (name: string, own: PropertyDescriptor) => {
      const before = Object.getOwnPropertyDescriptor(proto, name)
      Object.defineProperty(proto, name, { configurable: true, ...own })
      undo.push(() => {
        if (before) Object.defineProperty(proto, name, before)
        else Reflect.deleteProperty(proto, name)
      })
    }
    const most = () => LONG - heightNow()
    define('clientWidth', { get: () => 600 })
    define('offsetWidth', { get: () => 600 })
    define('clientHeight', { get: heightNow })
    define('scrollHeight', { get: () => LONG })
    define('scrollTop', {
      get(this: HTMLElement) {
        return Math.min(tops.get(this) ?? 0, most())
      },
      set(this: HTMLElement, y: number) {
        tops.set(this, Math.max(0, Math.min(y, most())))
      },
    })
    define('scrollTo', {
      value(this: HTMLElement, to: ScrollToOptions) {
        this.scrollTop = to.top ?? 0
      },
    })
  })
  afterEach(() => {
    for (const back of undo.splice(0)) back()
  })

  it('no part is drawn again, and each conversation stays where it was read', async () => {
    await loadParts('main', S3)
    const parts = boxes().map((id) => boxOf(id as 'a1'))
    const [atEnd, scrolledUp] = parts.map((box) => all('scroller', box)[0]!) as [
      HTMLElement,
      HTMLElement,
    ]
    atEnd.scrollTop = LONG
    atEnd.dispatchEvent(new Event('scroll'))
    scrolledUp.scrollTop = 50
    scrolledUp.dispatchEvent(new Event('scroll'))
    const check = async (shown: number) => {
      expect(strips()).toHaveLength(shown)
      await resizeMain(1200, heightNow())
      expect(boxes().map((id) => boxOf(id as 'a1'))).toEqual(parts)
      expect(parts.every((box) => box.isConnected)).toBe(true)
      expect(all('scroller')).toEqual([atEnd, scrolledUp])
      expect(atEnd.scrollTop).toBe(LONG - heightNow())
      expect(scrolledUp.scrollTop).toBe(50)
    }
    await check(0)
    await reopen()
    await check(1)
    stopRestore()
    await settle()
    await check(0)
  })
})
