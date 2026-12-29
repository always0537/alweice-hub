// The mouse wheel on the tab bar of the main area and on the file lists' tabs (PRD-70).
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { activePane, addPane } from '../src/files/extraPanes'
import { resetTree } from '../src/files/tree'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { activeTab, TABS_KEY, type Tab } from '../src/workspace/tabs'
import { give, useAnyCore } from './any-core'
import {
  answer,
  open,
  sessionOf,
  setScreenWidth,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { dir, LIST, page } from './tree-helpers'

useFakeCore()
useAnyCore()

function setWidth(px: number) {
  setScreenWidth(px)
  Object.defineProperty(window, 'innerWidth', { value: px, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

beforeEach(() => {
  resetRightPanel()
  resetTree()
})
afterEach(() => {
  closeRightPanel()
  setWidth(1024)
})

function signedIn() {
  answer('GET /api/auth/state', state(true, true))
  const sessions = ['S1', 'S2'].map((id) => sessionOf(id, { cwd: '/w/p' }))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const { id } of sessions) answer(`GET /api/sessions/${id}/items`, 'pending')
}

/** `el` 200px wide with tabs of `content` px in it, scrolled to 100. */
function sized(el: Element, content: number): HTMLElement {
  Object.defineProperty(el, 'clientWidth', { value: 200, configurable: true })
  Object.defineProperty(el, 'scrollWidth', { value: content, configurable: true })
  el.scrollLeft = 100
  return el as HTMLElement
}

async function mainTabs(content: number) {
  signedIn()
  const tabs: Tab[] = ['S1', 'S2'].map((id) => ({ kind: 'session', machine: 'local', id }))
  sessionStorage.setItem(TABS_KEY, JSON.stringify({ tabs, active: null }))
  await open('/sessions/S1')
  return sized(wrapper.get('[data-test=tab-strip]').element, content)
}

async function paneTabs(content: number) {
  setWidth(375)
  signedIn()
  for (const path of ['/w/p', '/w/x']) give(LIST(path), page(path, [dir('a')]))
  await open('/sessions/S1')
  openRightPanel()
  addPane({ machine: 'local', path: '/w/x' })
  await settle()
  return sized(wrapper.get('[data-test=pane-tabs] [role=tablist]').element, content)
}

/** Turns the wheel over a tab in `strip`; answers whether the browser's own action was stopped. */
async function wheel(strip: HTMLElement, init: WheelEventInit): Promise<boolean> {
  const e = new WheelEvent('wheel', { bubbles: true, cancelable: true, ...init })
  strip.querySelector('button')!.dispatchEvent(e)
  await settle()
  return e.defaultPrevented
}

describe.each([
  ['the tab bar', mainTabs, () => activeTab.value],
  ["the file lists' tabs", paneTabs, () => activePane.value],
])('%s', (_, start, current) => {
  it('goes right as the wheel turns down and left as it turns up, the current tab staying', async () => {
    const strip = await start(1000)
    const [before, focused] = [current(), document.activeElement]
    expect(before).toBeTruthy()
    expect(await wheel(strip, { deltaY: 50 })).toBe(true)
    expect(strip.scrollLeft).toBe(150)
    expect(await wheel(strip, { deltaY: -80 })).toBe(true)
    expect(strip.scrollLeft).toBe(70)
    expect(current()).toEqual(before)
    expect(document.activeElement).toBe(focused)
  })

  it('takes a wheel that counts in lines or pages', async () => {
    const strip = await start(1000)
    await wheel(strip, { deltaY: 3, deltaMode: WheelEvent.DOM_DELTA_LINE })
    expect(strip.scrollLeft).toBe(148)
    await wheel(strip, { deltaY: 1, deltaMode: WheelEvent.DOM_DELTA_PAGE })
    expect(strip.scrollLeft).toBe(348)
  })

  it.each<[string, number, WheelEventInit]>([
    ['all the tabs fit', 200, {}],
    ['Ctrl is held', 1000, { ctrlKey: true }],
    ['Shift is held', 1000, { shiftKey: true }],
    ['it goes sideways itself', 1000, { deltaX: 5 }],
  ])('leaves it to the browser when %s', async (_why, content, init) => {
    const strip = await start(content)
    expect(await wheel(strip, { deltaY: 50, ...init })).toBe(false)
    expect(strip.scrollLeft).toBe(100)
  })
})
