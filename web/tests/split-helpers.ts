// The whole app with its main area split into parts (PRD-42): what jsdom does not do, the size of
// the main area and of what is in it, and the tabs a test starts from.
import { afterEach, beforeEach, vi } from 'vitest'
import type { Item } from '../src/api'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { resetRightPanel } from '../src/workspace/layout'
import {
  type Box,
  type Layout,
  type PartBox,
  type PartId,
  partsIn,
  type Rect,
  rectsOf,
} from '../src/workspace/parts'
import { layout, parts, tabKey, TABS_KEY, type Tab } from '../src/workspace/tabs'
import { fakeResizes } from './resize-helpers'
import { answer, lastSocket, open, sessionOf, settle, state, wrapper } from './harness'

/** Where the main area is on the page. */
export const AT = { x: 100, y: 50 }
const BAR = 36
const size = { width: 1200, height: 800 }
let resized: () => void

/** The parts and what is in them measure as their styles say, in a main area of 1200×800. */
export function useSplitApp(): void {
  beforeEach(() => {
    Object.assign(size, { width: 1200, height: 800 })
    ;({ resized } = fakeResizes())
    resetRightPanel()
    resetFileTabs()
    const measured = HTMLElement.prototype.getBoundingClientRect
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.dataset.test === 'parts') return new DOMRect(AT.x, AT.y, size.width, size.height)
      const box = this.closest<HTMLElement>('[data-part-box]')
      if (box === null) return measured.call(this)
      const { x, y, width, height } = placeOf(box)
      if (box === this) return new DOMRect(AT.x + x, AT.y + y, width, height)
      return new DOMRect(AT.x + x, AT.y + y + BAR, width, height - BAR)
    })
  })
  afterEach(() => {
    wrapper?.unmount()
    vi.restoreAllMocks()
    setWindow(1024)
  })
}

/** The size the main area has once the app is opened. */
export function setMain(width: number, height: number): void {
  Object.assign(size, { width, height })
}
export async function resizeMain(width: number, height: number): Promise<void> {
  setMain(width, height)
  resized()
  await settle()
}

/** Before the app is opened; `windowWide` once it is. */
export function setWindow(px: number): void {
  Object.defineProperty(window, 'innerWidth', { value: px, configurable: true })
  window.dispatchEvent(new Event('resize'))
}
export async function windowWide(px: number): Promise<void> {
  setWindow(px)
  await settle()
}

/** Where the styles put it in the main area. */
export function placeOf(el: HTMLElement): Rect {
  if (el.style.width === '') return { x: 0, y: 0, ...size }
  const [x, y, width, height] = (['left', 'top', 'width', 'height'] as const).map((name) =>
    Number.parseFloat(el.style[name]),
  )
  return { x: x!, y: y!, width: width!, height: height! }
}

export const conversation = (id: string): Tab => ({ kind: 'session', machine: 'local', id })
export const file = (path: string): Tab => ({ kind: 'file', machine: 'local', path })

/** A part whose current tab is the first one. */
export const part = (id: PartId, ...tabs: Tab[]): PartBox => ({
  kind: 'part',
  id,
  tabs,
  active: tabs[0] ? tabKey(tabs[0]) : null,
})
const split = (dir: 'row' | 'column', items: Box[]): Box => ({
  kind: 'split',
  dir,
  items,
  sizes: items.map(() => 1 / items.length),
})
export const row = (...items: Box[]) => split('row', items)
export const column = (...items: Box[]) => split('column', items)

const agent = {
  id: 'A1',
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}
const IDS = ['S1', 'S2', 'S3', 'S4', 'S5']

/** The page loaded in a window that kept `root`, its part `current` the current one, at `path`. */
export async function start(root: Box, current: PartId = 'a1', path = '/sessions/S1'): Promise<void> {
  const kept: Layout = { root, current }
  sessionStorage.setItem(TABS_KEY, JSON.stringify({ v: 2, layout: kept, window: '' }))
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  const sessions = IDS.map((id) => sessionOf(id, { state: 'running' }))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) serveItems(s.id, [{ type: 'user', text: `says ${s.id}` }])
  answer(
    'POST /api/files/link',
    ...['c1', 'c2', 'c3', 'c4'].map((code) => ({ status: 200, body: { code } })),
  )
  await load(path)
}

export function serveItems(id: string, items: Item[]): void {
  answer(`GET /api/sessions/${id}/items`, {
    status: 200,
    body: {
      items,
      unavailable: false,
      session: sessionOf(id, { state: 'running' }),
      pending: [],
      queued: [],
      turnRunning: false,
      seq: 5,
      models: [],
      model: null,
      modes: [],
      mode: null,
    },
  })
}

export async function load(path: string): Promise<void> {
  await open(path)
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R' },
  })
  await settle()
}

export async function reload(path = '/sessions/S1'): Promise<void> {
  wrapper.unmount()
  resetSession()
  resetSessions()
  resetRightPanel()
  await load(path)
}

export const all = (name: string, within: ParentNode = document) => [
  ...within.querySelectorAll<HTMLElement>(`[data-test=${name}]`),
]
export const boxOf = (id: PartId) =>
  document.querySelector<HTMLElement>(`[data-part-box="${id}"]`)!
export const boxes = () =>
  [...document.querySelectorAll<HTMLElement>('[data-part-box]')].map((b) => b.dataset.partBox)
export const contentOf = (id: PartId) =>
  boxOf(id).querySelector<HTMLElement>('[data-part-content]')!
export const tabsOf = (id: PartId) => all('tab', boxOf(id))
export const buttonOf = (tab: Tab) => all('tab').find((b) => b.dataset.key === tabKey(tab))!
export const closerOf = (tab: Tab) => all('tab-close', buttonOf(tab).parentElement!)[0]!

/** The names of the tabs in each part, in the order the parts were made. */
export const names = () =>
  Object.fromEntries(
    parts.value.map((p) => [p.id, p.tabs.map((t) => (t.kind === 'session' ? t.id : t.path))]),
  )
/** Where the layout puts each part. */
export const places = () => Object.fromEntries(rectsOf(layout.value.root, size).parts)
export const partIds = () => partsIn(layout.value.root).map((p) => p.id)

export async function click(el: HTMLElement): Promise<void> {
  el.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
  el.click()
  await settle()
}
