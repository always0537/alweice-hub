// The group of windows closed last comes back (PRD-42 I10): which one, where its main window starts,
// and which of its detached windows open again.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { WindowRecord } from '../src/windows/records'
import type { Layout, Tab } from '../src/workspace/tabs'
import { tabKey } from '../src/workspace/parts'
import { fakeFile, typeAtEnd } from './edit-helpers'
import { fakeBrowser } from './edit-windows-helpers'
import {
  answer,
  FakeBroadcastChannel,
  later,
  setTouchPrimary,
  state,
  useFakeCore,
} from './harness'
import {
  arrive,
  blanks,
  conversation,
  fakeWindows,
  file,
  forgetWindows,
  type Opening,
  openWindow,
  shared,
  wait,
  type Win,
} from './windows-helpers'

useFakeCore()

beforeEach(() => {
  fakeWindows()
  // This window's screen; jsdom's has no size.
  screenIs({ availLeft: 0, availTop: 0, availWidth: 1920, availHeight: 1040 })
})
afterEach(() => {
  forgetWindows()
  Reflect.deleteProperty(navigator, 'permissions')
  vi.restoreAllMocks()
})

function screenIs(screen: object): void {
  vi.stubGlobal('screen', { width: 1920, height: 1080, ...screen })
}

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

/** The detached windows `w` opened, by their ids. */
const opened = (w: Win) => w.ctx.open.mock.calls.map(([, name]) => (name as string).split('.')[2])
const main = (more: Opening = {}) => openWindow({ name: `alweice.${G}.main`, ...more })
const lock = (w: Win, locked: boolean) => w.go(() => (w.lockState.locked = locked))
/** As long as the windows have to answer. */
const ASKED = 1000

describe('the detached windows open again', () => {
  it('once signed in and unlocked, and once for each time the page is loaded (V8)', async () => {
    put('main', [S1], { left: 100 })
    put(ID, [S2], { left: 100 })
    const w = await openWindow({ locked: true })
    await wait(10_000)
    expect(opened(w)).toEqual([])
    await lock(w, false)
    await wait(ASKED - 1)
    expect(opened(w)).toEqual([])
    await wait(1)
    expect(opened(w)).toEqual([ID])
    expect(blanks[0]!.location.replace).toHaveBeenCalledExactlyOnceWith('/')
    // It has its tabs from its record.
    expect(tabsKept(ID)).toEqual([S2])
    await lock(w, true)
    await lock(w, false)
    await wait(10_000)
    expect(opened(w)).toEqual([ID])
  })

  it('locked again before the others could answer: only on unlocking', async () => {
    put('main', [S1], { left: 100 })
    put(ID, [S2], { left: 100 })
    const w = await openWindow()
    await wait(500)
    await lock(w, true)
    await wait(10_000)
    expect(opened(w)).toEqual([])
    await lock(w, false)
    await wait(ASKED)
    expect(opened(w)).toEqual([ID])
  })

  it.each<[string, number | undefined, number | undefined, boolean]>([
    ['closed before the main window', 8999, 10_000, false],
    ['closed with it', 9000, 10_000, true],
    ['closed after it', 11_000, 10_000, true],
    ['that crashed', undefined, 10_000, true],
    ['closed at any time, when the main window crashed', 5000, undefined, true],
  ])('one %s (V9)', async (_, left, mainLeft, opens) => {
    put('main', [S1], { ...(mainLeft && { left: mainLeft }) })
    put(ID, [S2], { ...(left && { left }) })
    const w = await openWindow()
    await wait(ASKED)
    expect(opened(w)).toEqual(opens ? [ID] : [])
    expect(kept(ID) !== null).toBe(opens)
  })

  it('also when the page before was closed while still locked', async () => {
    put('main', [S1], { left: 100 })
    put(ID, [S2], { left: 100 })
    put(OTHER, [S3], { left: 1 })
    const before = await openWindow({ locked: true })
    await wait(60_000)
    await before.close()
    const w = await openWindow()
    await wait(ASKED)
    expect(opened(w)).toEqual([ID, OTHER])
  })

  it('not one that answers, however slowly (V10)', async () => {
    put(ID, [S2], { waiting: true })
    put(OTHER, [S3])
    const from = new FakeBroadcastChannel('alweice-windows')
    from.onmessage = ({ data }) => {
      if (data.type !== 'who-is' || data.id !== ID) return
      setTimeout(() => from.postMessage({ v: 1, type: 'i-am', group: G, ask: data.ask }), 900)
    }
    const w = await main()
    await wait(ASKED)
    expect(opened(w)).toEqual([OTHER])
  })

  it('are not cleared away as windows the user closed', async () => {
    put('main', [S1], { left: 100 })
    put(ID, [S2], { left: 100 })
    const w = await openWindow({ locked: true })
    await w.fire('storage', { key: keyOf(ID) })
    await wait(5000)
    expect(tabsKept(ID)).toEqual([S2])
  })

  it('also when the browser shows the page again as it was', async () => {
    const w = await main({ path: '/sessions/S1' })
    const one = await openWindow({ name: `alweice.${G}.${ID}`, opener: w.ref, path: '/sessions/S2' })
    await wait(ASKED)
    await w.fire('pagehide')
    await one.close()
    // No longer: a page kept that way does nothing meanwhile, and this one does.
    await wait(2000)
    await w.fire('pageshow', { persisted: true })
    await wait(ASKED)
    expect(opened(w)).toEqual([ID])
    expect(tabsKept(ID)).toEqual([S2])
  })

  it('and those still open stay as they are when the main window loads again (V14)', async () => {
    const w = await main({ path: '/sessions/S1' })
    const one = await openWindow({ name: `alweice.${G}.${ID}`, opener: w.ref, path: '/sessions/S2' })
    await one.go(() => one.openSession('local', 'S3'))
    const { layout } = one.record
    const again = await w.reload()
    await wait(10_000)
    expect(opened(again)).toEqual([])
    expect(one.shown).toEqual(['S2', 'S3'])
    expect(one.record.layout).toEqual(layout)
    expect(one.ctx.close).not.toHaveBeenCalled()
  })
})

describe('where they open (V11)', () => {
  const bounds = { x: 100, y: 200, width: 900, height: 600 }
  const beside = 'popup,left=40,top=50,width=900,height=600'
  async function placeOf(bounds: WindowRecord['bounds']): Promise<string> {
    put(ID, [S2], { bounds })
    const w = await main()
    await wait(ASKED)
    return w.ctx.open.mock.calls[0]![2] as string
  }
  /** The browser's answer about the other screens, and what it says there are. */
  function screensAre(state: string, ...screens: object[]) {
    const details = vi.fn(async () => ({ screens }))
    vi.stubGlobal('getScreenDetails', details)
    const query = async () => ({ state })
    Object.defineProperty(navigator, 'permissions', { value: { query }, configurable: true })
    return details
  }
  const right = { availLeft: 1920, availTop: 0, availWidth: 1000, availHeight: 1000 }

  it('is where they were, as big as they were', async () => {
    expect(await placeOf(bounds)).toBe('popup,left=100,top=200,width=900,height=600')
  })

  it.each([
    ['on the left of', { ...bounds, x: -900 }],
    ['below', { ...bounds, y: 1040 }],
  ])('is beside the main window for one %s every screen', async (_, at) => {
    expect(await placeOf(at)).toBe(beside)
  })

  it('without a place is beside the main window, and as big', async () => {
    expect(await placeOf(null)).toBe('popup,left=40,top=50,width=1280,height=720')
  })

  it('may be another screen, when the browser may tell of it', async () => {
    screensAre('granted', { availLeft: 0, availTop: 0, availWidth: 1920, availHeight: 1040 }, right)
    expect(await placeOf({ ...bounds, x: 2000 })).toBe('popup,left=2000,top=200,width=900,height=600')
  })

  it('goes by the screen of the main window alone, when it may not', async () => {
    const details = screensAre('prompt', right)
    expect(await placeOf({ ...bounds, x: 2000 })).toBe(beside)
    expect(details).not.toHaveBeenCalled()
  })
})

it.each([
  ['locked', { locked: true }],
  ['not signed in yet', { signedIn: false }],
])('signed out while %s, none opens after signing in again (V15)', async (_, how) => {
  put('main', [S1], { left: 100 })
  put(ID, [S2], { left: 100 })
  const w = await openWindow(how)
  await w.go(() => (w.session.signedIn = false))
  await w.go(() => Object.assign(w.session, { signedIn: true }))
  await lock(w, false)
  await wait(10_000)
  expect(opened(w)).toEqual([])
  expect(kept(ID)).toBeNull()
})

describe('the browser blocks them (V12)', () => {
  const bounds = { x: 5000, y: 200, width: 900, height: 600 }
  /** Loads the page again; the browser blocks all windows but `allowed`. */
  async function load(w: Win, ...allowed: string[]): Promise<Win> {
    const real = w.ctx.open.getMockImplementation() as (...args: unknown[]) => unknown
    w.ctx.open.mockImplementation((url: string, name: string) =>
      allowed.includes(name.split('.')[2]!) ? real(url, name) : null,
    )
    const next = await w.reload()
    await wait(ASKED)
    w.ctx.open.mockImplementation(real)
    return next
  }

  it('all or some: they wait with their tabs, and open once it lets them', async () => {
    const before = await main()
    put(ID, [S2, S3], { bounds })
    put(OTHER, [S4])
    let w = await load(before)
    expect(w.blockedWindows.value).toBe(2)
    expect(kept(ID)).toMatchObject({ waiting: true, bounds, layout: layoutOf(S2, S3) })
    expect(kept(OTHER)).toMatchObject({ waiting: true, layout: layoutOf(S4) })

    w = await load(w)
    expect(w.blockedWindows.value).toBe(2)
    expect(kept(ID)).toMatchObject({ waiting: true, bounds, layout: layoutOf(S2, S3) })

    w = await load(w, OTHER)
    expect(w.blockedWindows.value).toBe(1)
    expect(kept(ID)!.waiting).toBe(true)
    expect(kept(OTHER)!.waiting).toBeUndefined()

    w = await load(w, ID, OTHER)
    expect(w.blockedWindows.value).toBe(0)
    expect(kept(ID)!.waiting).toBeUndefined()
    expect(tabsKept(ID)).toEqual([S2, S3])
  })

  it('and signing out forgets them', async () => {
    const before = await main()
    put(ID, [S2])
    const w = await load(before)
    await w.go(() => (w.session.signedIn = false))
    expect(w.blockedWindows.value).toBe(0)
    expect(kept(ID)).toBeNull()
  })
})

describe('a tab of a window that waits, opened somewhere else (V13)', () => {
  const FILE = file('C:\\Work\\a.txt')
  async function blocked(): Promise<Win> {
    put(ID, [S2, FILE])
    put(OTHER, [S3])
    const w = await openWindow({ name: `alweice.${G}.main`, path: '/sessions/S1' }, false)
    w.ctx.open.mockImplementation(() => null)
    await wait(200 + ASKED)
    expect(w.blockedWindows.value).toBe(2)
    return w
  }

  it('in the main window goes from it; without any left it no longer waits', async () => {
    const w = await blocked()
    w.machinesState.localOs = 'windows'
    await w.go(() => w.openSession('local', 'S4'))
    expect(tabsKept(ID)).toEqual([S2, FILE])
    await w.go(() => w.insertTab(file('c:/work/A.TXT'), null))
    expect(kept(ID)).toMatchObject({ waiting: true, layout: layoutOf(S2) })
    expect(w.blockedWindows.value).toBe(2)
    await w.go(() => w.openSession('local', 'S3'))
    expect(kept(OTHER)).toBeNull()
    expect(w.blockedWindows.value).toBe(1)
    await w.go(() => w.openSession('local', 'S2'))
    expect(kept(ID)).toBeNull()
    expect(w.blockedWindows.value).toBe(0)
  })

  it('in another detached window does the same, but not in another group', async () => {
    const w = await blocked()
    await openWindow({ name: `alweice.${H}.${'d'.repeat(32)}`, path: '/sessions/S2' })
    expect(tabsKept(ID)).toEqual([S2, FILE])
    const third = { name: `alweice.${G}.${'d'.repeat(32)}`, opener: w.ref, path: '/sessions/S2' }
    const one = await openWindow(third)
    expect(tabsKept(ID)).toEqual([FILE])
    expect(kept(ID)!.waiting).toBe(true)
    expect(w.blockedWindows.value).toBe(2)
    await one.go(() => one.openSession('local', 'S3'))
    expect(kept(OTHER)).toBeNull()
    expect(w.blockedWindows.value).toBe(1)
  })
})

describe("the address's file (V22, V23)", () => {
  const PATH = '/w/a.txt'
  const found = { status: 200, body: { machine: 'local', path: PATH } }

  it('comes out of the detached window that has it before that one opens', async () => {
    const link = later()
    answer('POST /api/files/link/resolve', link.reply)
    put('main', [S1], { left: 100 })
    put(ID, [S2, file(PATH)], { left: 100 })
    put(OTHER, [file(PATH)], { left: 100 })
    const w = await openWindow({ path: '/files/c1' })
    await wait(3000)
    expect(opened(w)).toEqual([])
    link.give(found)
    await arrive()
    expect(w.shown).toEqual(['S1', PATH])
    await wait(ASKED)
    expect(opened(w)).toEqual([ID])
    expect(tabsKept(ID)).toEqual([S2])
    expect(kept(OTHER)).toBeNull()
  })

  it('with the words that were not saved there', async () => {
    fakeBrowser()
    fakeWindows()
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    answer('POST /api/files/link/resolve', found)
    fakeFile(PATH, 'ab').failSaves('DISK_FULL', 507)
    const settled = async (ms: number) => {
      await wait(ms)
      for (let i = 0; i < 3; i++) await arrive()
    }
    const before = await main({ moves: true, path: '/sessions/S1' })
    const one = await openWindow({
      name: `alweice.${G}.${ID}`,
      opener: before.ref,
      moves: true,
      path: '/sessions/S2',
    })
    await one.go(() => one.insertTab(file(PATH), null))
    const doc = one.run(() => one.openEdit('local', PATH))
    await settled(300)
    one.run(() => typeAtEnd(doc, 'WORDS'))
    await settled(1000)
    await before.close()
    await one.close()

    const w = await openWindow({ path: '/files/c1', moves: true })
    await settled(ASKED)
    expect(w.shown).toEqual(['S1', PATH])
    expect(tabsKept(ID)).toEqual([S2])
    const here = w.run(() => w.openEdit('local', PATH))
    // Read from the database first, then the other windows are asked.
    await settled(0)
    await settled(300)
    expect(here.text()).toBe('abWORDS')
  })

  it.each<[string, number, Parameters<typeof answer>[1]]>([
    ['at once when it cannot be found', 0, { status: 404, body: { error: { code: 'NOT_FOUND', message: '' } } }],
    ['after 5 seconds without an answer', 5000, 'pending'],
  ])('they open %s', async (_, ms, reply) => {
    answer('POST /api/files/link/resolve', reply)
    put(ID, [S2])
    const w = await main({ path: '/files/c1' })
    // Asked from the moment it is known who this window is, 200 ms after it was loaded.
    await wait(ms + ASKED - 1)
    expect(opened(w)).toEqual([])
    await wait(1)
    expect(opened(w)).toEqual([ID])
  })

  it('is waited for only when the address is a file', async () => {
    put(ID, [S2])
    const w = await openWindow(
      {
        name: `alweice.${G}.main`,
        path: '/sessions/S1',
        setup: (tabs) => tabs.setElsewhere(() => new Promise(() => {})),
      },
      false,
    )
    await wait(200 + ASKED)
    expect(opened(w)).toEqual([ID])
  })
})
