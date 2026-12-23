// What a detached window shows (PRD-42 decisions 2 and 18): its tabs and their content, however
// narrow it is, and nothing it keeps of the two sides it does not have.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { nextTick } from 'vue'
import { eventsState } from '../src/events'
import { lockNow } from '../src/lock'
import { becomeMain, decideMe } from '../src/windows/me'
import { stopMessages } from '../src/windows/messages'
import { clearWant, putRecord } from '../src/windows/records'
import {
  narrowScreen,
  openRightPanel,
  resetRightPanel,
  rightPanel,
  rightPanelShown,
} from '../src/workspace/layout'
import { oneEmptyPart } from '../src/workspace/parts'
import { insertTab, type Tab, tabKey, tabs } from '../src/workspace/tabs'
import { answer, calls, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

const has = (name: string) => wrapper.find(`[data-test=${name}]`).exists()
const lists = () => calls.filter((c) => c.path.includes('/files/list'))
async function resize(px: number) {
  Object.defineProperty(window, 'innerWidth', { value: px, configurable: true })
  window.dispatchEvent(new Event('resize'))
  await nextTick()
}

/** What the main window keeps of its sides. */
const KEPT = {
  'alweice-hub-sidebar': '{"width":300,"collapsed":false}',
  'alweice-hub-right-panel': '{"width":300,"open":true}',
  'alweice-hub-panel-last': '{"kept":"panel"}',
  'alweice-hub-panes-last': '{"kept":"panes"}',
}
const keptNow = () =>
  Object.fromEntries(
    [localStorage, sessionStorage].flatMap((s) =>
      Object.keys(s)
        .filter((k) => /^alweice-hub-(sidebar|right-panel|panel|panes)/.test(k))
        .map((k) => [k, s.getItem(k)]),
    ),
  )

beforeEach(async () => {
  for (const [key, value] of Object.entries(KEPT)) localStorage.setItem(key, value)
  resetRightPanel()
  window.name = `alweice.${'a'.repeat(32)}.${'b'.repeat(32)}`
  await decideMe()
  const s = sessionOf('S1')
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions: [s], seq: 0, run: 'R' } })
  answer('GET /api/sessions/S1/items', 'pending')
  const folder = { path: s.cwd, parent: '/', roots: ['/'], total: 0, offset: 0, entries: [], mtime: 1 }
  answer(`GET /api/files/list?path=${encodeURIComponent(s.cwd)}&offset=0`, { status: 200, body: folder })
  answer('POST /api/files/watch', { status: 200, body: { lease: 'L', watching: [s.cwd], fallback: [] } })
  answer('POST /api/files/stat', {
    status: 200,
    body: { items: [{ path: s.cwd, kind: 'dir', mtime: 1 }] },
  })
})
afterEach(() => {
  stopMessages()
  eventsState.reconnecting = false
  window.name = ''
  Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true })
})

describe('a detached window', () => {
  it.each([1280, 375])('%i px wide has its tabs and their content only', async (px) => {
    await resize(px)
    await open('/sessions/S1')
    expect(wrapper.findAll('[data-test=tab]')).toHaveLength(1)
    expect(has('content')).toBe(true)
    expect(wrapper.get('[data-test=tab-bar]').isVisible()).toBe(true)
    for (const name of ['sidebar', 'right-panel', 'show-sidebar', 'files-button', 'narrow-bar']) {
      expect(has(name), name).toBe(false)
    }
    expect(narrowScreen.value).toBe(false)
    expect(rightPanelShown.value).toBe(false)

    eventsState.reconnecting = true
    await settle()
    expect(has('reconnecting')).toBe(true)
  })

  it('says Loading… until the tab it was opened for is there', async () => {
    const tab: Tab = { kind: 'session', machine: 'local', id: 'S1' }
    const want = { from: 'main', key: tabKey(tab), tab, nonce: 'n1' }
    putRecord('b'.repeat(32), { v: 1, at: 1, layout: oneEmptyPart('a1'), bounds: null, want })
    await open('/')
    expect(wrapper.get('[data-test=content]').text()).toBe('Loading…')
    insertTab(tab, null)
    clearWant()
    await settle()
    expect(has('content-loading')).toBe(false)
    expect(has('conversation-body') || has('items-loading')).toBe(true)
  })

  it('is the lock screen while locked', async () => {
    await open('/sessions/S1')
    void lockNow()
    await settle()
    expect(has('lock-screen')).toBe(true)
    expect(has('tab-bar')).toBe(false)
  })

  it('changes nothing kept of the sides, and reads no folder', async () => {
    await resize(1280)
    await open('/sessions/S1')
    await resize(500)
    openRightPanel()
    await settle()
    await resize(1280)
    wrapper.unmount()
    expect(keptNow()).toEqual(KEPT)
    expect(lists()).toEqual([])
  })

  it('that is a main window from now on gets them, with its tabs as they are', async () => {
    await resize(1280)
    await open('/sessions/S1')
    const before = tabs.value
    becomeMain(true)
    await settle()
    expect(has('sidebar')).toBe(true)
    expect(has('right-panel')).toBe(true)
    expect(has('files-button')).toBe(true)
    expect(has('narrow-bar')).toBe(true)
    expect(lists()).toHaveLength(1)
    expect(tabs.value).toBe(before)
    await wrapper.get('[data-test=hide-sidebar]').trigger('click')
    expect(has('show-sidebar')).toBe(true)
    await resize(375)
    expect(narrowScreen.value).toBe(true)
    expect(has('tab-bar')).toBe(false)
  })

  it('fits them to its width when it gets them', async () => {
    await resize(900)
    await open('/sessions/S1')
    becomeMain(true)
    await settle()
    // Room for one of the two only.
    expect(rightPanel.open).toBe(false)
  })
})
