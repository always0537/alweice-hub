// The group of windows closed last comes back (PRD-42 I10): which one, where its main window starts,
// and which of its detached windows open again.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { WindowRecord } from '../src/windows/records'
import type { Layout, Tab } from '../src/workspace/tabs'
import { tabKey } from '../src/workspace/parts'
import { FakeBroadcastChannel, setTouchPrimary, useFakeCore } from './harness'
import {
  conversation,
  fakeWindows,
  forgetWindows,
  openWindow,
  shared,
  wait,
  type Win,
} from './windows-helpers'

useFakeCore()

beforeEach(fakeWindows)
afterEach(() => {
  forgetWindows()
  vi.restoreAllMocks()
})

const G = 'a'.repeat(32)
const H = 'e'.repeat(32)
const ID = 'b'.repeat(32)
const OTHER = 'c'.repeat(32)
const [S1, S2, S3, S4] = ['S1', 'S2', 'S3', 'S4'].map(conversation) as [Tab, Tab, Tab, Tab]

const layoutOf = (...tabs: Tab[]): Layout => ({
  root: { kind: 'part', id: 'a1', tabs, active: tabs[0] ? tabKey(tabs[0]) : null },
  current: 'a1',
})
const keyOf = (id: string, group = G) => `alweice-hub-win.${group}.${id}`
/** What window `id` left behind. */
function put(id: string, tabs: Tab[], more: Partial<WindowRecord> = {}, group = G): void {
  const record = { v: 1, layout: layoutOf(...tabs), bounds: null, at: 1, ...more }
  shared.setItem(keyOf(id, group), JSON.stringify(record))
}
const kept = (id: string, group = G): WindowRecord | null =>
  JSON.parse(shared.getItem(keyOf(id, group)) ?? 'null')
const tabsKept = (id: string) =>
  (kept(id)?.layout.root as { tabs: Tab[] } | undefined)?.tabs ?? null
const groups = () => new Set([...shared.map.keys()].map((k) => k.split('.')[1]))
const pathOf = (w: Win) => w.router.currentRoute.value.fullPath

describe('which group (V1)', () => {
  it.each<[string, Partial<WindowRecord>, Partial<WindowRecord>]>([
    ['closed last', { left: 200, at: 200 }, { left: 100, at: 900 }],
    ['written last, when it crashed', { at: 300 }, { left: 200, at: 200 }],
    ['closed after the other one crashed', { left: 300, at: 300 }, { at: 200 }],
  ])('the one %s', async (_, last, before) => {
    put('main', [S1], last)
    put('main', [S2], before, H)
    const w = await openWindow()
    expect(w.me.value).toEqual({ group: G, id: 'main', main: true })
    expect(w.name).toBe(`alweice.${G}.main`)
    expect(w.shown).toEqual(['S1'])
  })

  it('not one without a main window', async () => {
    put('main', [S1], { left: 100 })
    put(ID, [S2], { left: 200 }, H)
    expect((await openWindow()).me.value!.group).toBe(G)
  })
})

describe('the main window that comes back (V2)', () => {
  it('has its parts, their sizes and their tabs, and the address of the current one', async () => {
    const one = await openWindow()
    for (const id of ['S1', 'S2', 'S3']) await one.go(() => one.openSession('local', id))
    await one.go(() => one.moveTab(tabKey(S3), { part: 'a1', side: 'right' }))
    await one.go(() => one.resizeSplit([], 0, 100, { width: 1200, height: 800 }))
    await one.go(() => one.showTab(tabKey(S1)))
    const { self } = one
    const layout = one.layout.value
    await one.close()

    const two = await openWindow()
    expect(two.self).toBe(self)
    expect(two.layout.value).toEqual(layout)
    expect(pathOf(two)).toBe('/sessions/S1')
    expect(groups()).toEqual(new Set([self.split('.')[0]]))
    // From then on as any other: loaded again, it goes by what it kept itself.
    const again = await two.reload()
    expect(again.self).toBe(self)
    expect(again.layout.value).toEqual(layout)
  })

  it('waits no longer for it than for the answer of other windows', async () => {
    put('main', [S1])
    put(ID, [S2])
    const w = await openWindow({ path: '/sessions/S2' }, false)
    await wait(199)
    expect(w.shown).toEqual([])
    await wait(1)
    expect(w.shown).toEqual(['S1', 'S2'])
  })
})

it('with another main window there it has no tabs, and nothing is forgotten (V3)', async () => {
  await openWindow({ name: `alweice.${G}.main`, path: '/sessions/S1' })
  put('main', [S2], { left: 100 }, H)
  put(ID, [S3], { left: 100 }, H)
  const w = await openWindow({ path: '/sessions/S3' })
  expect([G, H]).not.toContain(w.me.value!.group)
  expect(w.shown).toEqual(['S3'])
  await wait(1000)
  expect(kept('main', H)).not.toBeNull()
  expect(kept(ID, H)).not.toBeNull()
})

it('forgets the other groups, but not one with a window that answers (V4)', async () => {
  const third = 'f'.repeat(32)
  put('main', [S1], { left: 300 })
  put('main', [S2], { left: 200 }, H)
  put(ID, [S3], {}, H)
  put('main', [S2], { left: 100 }, third)
  shared.setItem(keyOf(OTHER, third), 'not a record')
  // Its main window crashed, and it is not told yet.
  await openWindow({ name: `alweice.${H}.${ID}`, path: '/sessions/S3' })
  await openWindow()
  await wait(200)
  expect(groups()).toEqual(new Set([G, H]))
  expect(kept('main', H)).not.toBeNull()
})

describe('the first time, without any group (V5)', () => {
  const LAST = 'alweice-hub-tabs-last'
  it('starts once from the tabs an older Hub kept, in one part', async () => {
    shared.setItem(LAST, JSON.stringify({ tabs: [S1, S2], active: tabKey(S2) }))
    const one = await openWindow()
    expect(one.parts.value).toHaveLength(1)
    expect(one.shown).toEqual(['S1', 'S2'])
    expect(pathOf(one)).toBe('/sessions/S2')
    expect(shared.getItem(LAST)).toBeNull()

    await one.go(() => one.openSession('local', 'S3'))
    expect(shared.getItem(LAST)).toBeNull()
    await one.close()
    for (const key of [...shared.map.keys()]) shared.removeItem(key)
    expect((await openWindow()).shown).toEqual([])
  })

  it('leaves them alone while there is a group', async () => {
    shared.setItem(LAST, JSON.stringify({ tabs: [S2], active: null }))
    put('main', [S1])
    expect((await openWindow()).shown).toEqual(['S1'])
  })
})

it('loaded again it asks for no other main window, and waits for nothing (V6)', async () => {
  const one = await openWindow()
  await one.go(() => one.openSession('local', 'S1'))
  put('main', [S2], { left: Date.now() + 1000 }, H)
  const post = vi.spyOn(FakeBroadcastChannel.prototype, 'postMessage')
  const { self } = one
  const again = await one.reload({}, false)
  expect(again.shown).toEqual(['S1'])
  await wait(1000)
  expect(again.self).toBe(self)
  expect(again.shown).toEqual(['S1'])
  expect(post.mock.calls.map(([m]) => (m as { type: string }).type)).not.toContain('mains')
  expect(kept('main', H)).not.toBeNull()
})

describe("the address's conversation (V7)", () => {
  it.each(['/sessions/S3', '/sessions/S3?from=notification'])(
    'at %s comes out of the detached window that has it',
    async (path) => {
      put('main', [S1], { left: 100 })
      put(ID, [S2, S3], { left: 100 })
      put(OTHER, [S4], { left: 100 })
      const w = await openWindow({ path })
      expect(w.shown).toEqual(['S1', 'S3'])
      expect(pathOf(w)).toBe(path)
      expect(tabsKept(ID)).toEqual([S2])
      expect(tabsKept(OTHER)).toEqual([S4])
    },
  )

  it('leaves no window without tabs behind', async () => {
    put('main', [S1], { left: 100 })
    put(ID, [S3], { left: 100 })
    const w = await openWindow({ path: '/sessions/S3' })
    expect(w.shown).toEqual(['S1', 'S3'])
    expect(kept(ID)).toBeNull()
  })

  it('stays in the record of a window that is open', async () => {
    put('main', [S1], { left: 100 })
    const one = await openWindow({ name: `alweice.${G}.${ID}`, path: '/sessions/S3' })
    await openWindow({ path: '/sessions/S3' })
    expect(one.record.layout).toEqual(one.layout.value)
  })
})

it('phones and tablets have none of this (V16)', async () => {
  setTouchPrimary(true)
  put('main', [S1], { left: 100 })
  put(ID, [S2], { left: 100 })
  const before = new Map(shared.map)
  const w = await openWindow()
  await wait(10_000)
  expect(w.me.value).toBeNull()
  expect(w.shown).toEqual([])
  expect(shared.map).toEqual(before)
  expect(w.ctx.open).not.toHaveBeenCalled()
})
