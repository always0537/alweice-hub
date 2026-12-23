// What the Hub windows of one browser know of each other (PRD-42): which window each is, the
// records of their tabs, where a new one starts, and signing out.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Layout, Tab } from '../src/workspace/tabs'
import { arrive as arriveKept, fakeBrowser, keep, kept } from './edit-windows-helpers'
import {
  answer,
  error,
  FakeBroadcastChannel,
  lastSocket,
  setTouchPrimary,
  useFakeCore,
} from './harness'
import {
  arrive,
  conversation,
  file,
  fakeWindows,
  forgetWindows,
  type Opening,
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
const ID = 'b'.repeat(32)
const HEX = /^[0-9a-f]{32}$/
const last = () => JSON.parse(shared.getItem('alweice-hub-tabs-last') ?? 'null')

async function opened(w: Win, ...ids: string[]) {
  for (const id of ids) await w.go(() => w.openSession('local', id))
}

describe('which window it is', () => {
  it('goes by its name', async () => {
    const main = await openWindow({ name: `alweice.${G}.main` })
    expect(main.me.value).toEqual({ group: G, id: 'main', main: true })
    const detached = await openWindow({ name: `alweice.${G}.${ID}` })
    expect(detached.me.value).toEqual({ group: G, id: ID, main: false })
  })

  it('without a name goes by what it kept, and takes the name back', async () => {
    const kept = { v: 2, layout: null, window: `${G}.${ID}` }
    const w = await openWindow({ storage: { 'alweice-hub-tabs': JSON.stringify(kept) } })
    expect(w.me.value).toEqual({ group: G, id: ID, main: false })
    expect(w.name).toBe(`alweice.${G}.${ID}`)
  })

  it('with neither is a main window of a new group', async () => {
    const [one, two] = [await openWindow(), await openWindow()]
    for (const w of [one, two]) {
      expect(w.me.value).toMatchObject({ id: 'main', main: true })
      expect(w.me.value!.group).toMatch(HEX)
      expect(w.name).toBe(`alweice.${w.me.value!.group}.main`)
    }
    expect(one.me.value!.group).not.toBe(two.me.value!.group)
  })

  it.each(['checkout', `alweice.${G}`, `alweice.${G}.other`, `alweice.${G}.main.x`])(
    'does not go by the name %s, which another site left',
    async (name) => {
      const w = await openWindow({ name })
      expect(w.me.value).toMatchObject({ id: 'main', main: true })
      expect(w.me.value!.group).not.toBe(G)
      expect(w.name).toBe(`alweice.${w.self}`)
    },
  )

  it('goes on with the tabs an older Hub kept', async () => {
    const tabs = { tabs: [conversation('S1')], active: null }
    const w = await openWindow({ storage: { 'alweice-hub-tabs': JSON.stringify(tabs) } })
    expect(w.shown).toEqual(['S1'])
    expect((await w.reload()).shown).toEqual(['S1'])
  })

  it('is not asked on phones and tablets, where nothing changes', async () => {
    setTouchPrimary(true)
    const w = await openWindow({ name: 'x' })
    await opened(w, 'S1')
    await w.fire('blur')
    await wait(5000)
    expect(w.me.value).toBeNull()
    expect(w.name).toBe('x')
    expect([...shared.map.keys()].filter((k) => k.startsWith('alweice-hub-win.'))).toEqual([])
    expect(FakeBroadcastChannel.open.map((c) => c.name)).not.toContain('alweice-windows')
    expect(last().tabs).toEqual([conversation('S1')])
    const next = await openWindow()
    expect(next.shown).toEqual(['S1'])
    expect(next.router.currentRoute.value.path).toBe('/sessions/S1')
  })
})

describe('a window that was duplicated', () => {
  it('is a new main window with only the tab of its address', async () => {
    const one = await openWindow()
    await opened(one, 'S1', 'S2')
    const guard = vi.fn(async () => false)
    const { self, storage } = one
    const two = await openWindow({
      storage: one.storage,
      path: '/sessions/S1',
      setup(tabs) {
        expect(tabs.tabs.value).toHaveLength(2)
        tabs.setCloseGuard(guard)
      },
    })
    await two.settled

    expect(two.me.value).toMatchObject({ id: 'main', main: true })
    expect(two.self).not.toBe(self)
    expect(two.name).toBe(`alweice.${two.self}`)
    expect(two.shown).toEqual(['S1'])
    expect(two.router.currentRoute.value.path).toBe('/sessions/S1')
    expect(guard).not.toHaveBeenCalled()
    expect(one.self).toBe(self)
    expect(one.storage).toEqual(storage)
    // The tabs of the other one are still those a new window starts from.
    expect(last().tabs).toEqual([conversation('S1'), conversation('S2')])

    const again = await two.reload()
    expect(again.self).toBe(two.self)
    expect(again.shown).toEqual(['S1'])
  })

  it("leaves the other one's unsaved words alone", async () => {
    fakeBrowser()
    fakeWindows()
    const storage = {
      'alweice-hub-tabs': JSON.stringify({ tabs: [file('/w/a.txt')], active: null }),
      'alweice-window': 'w1',
    }
    const words = { base: 'ab', baseHash: 'h', encoding: 'utf-8', picked: false, bom: false }
    const row = { ...words, eol: 'lf', changes: [2, [0, 'c']], sent: null, at: 1 }
    await keep(['w1', 'local', '/w/a.txt'], row as unknown as Parameters<typeof keep>[1])
    const one = await openWindow({ storage })
    await one.go(() => void one.startEdits())
    await wait(200)
    await arriveKept()
    const two = await openWindow({ storage: one.storage }, false)
    await two.go(() => void two.startEdits())
    await wait(200)
    await arriveKept()
    expect(two.shown).toEqual([])
    expect([...(await kept())]).toEqual([['w1 local /w/a.txt', row]])
  })

  it('at / has no tabs, and is asked about by the name it was copied with', async () => {
    const one = await openWindow({ name: `alweice.${G}.${ID}`, path: '/sessions/S1' })
    const two = await openWindow({ name: one.name, storage: one.storage })
    expect(two.me.value!.main).toBe(true)
    expect(two.shown).toEqual([])
    expect(one.shown).toEqual(['S1'])
  })

  it.each([0, 50])('of two loaded %i ms apart only the later one changes', async (ms) => {
    const name = `alweice.${G}.main`
    // Of two loaded at once the lower nonce stays.
    vi.spyOn(crypto, 'getRandomValues').mockImplementation(
      ((n) => (bytes: Uint8Array) => bytes.fill(++n))(0) as typeof crypto.getRandomValues,
    )
    const one = await openWindow({ name }, false)
    if (ms > 0) await wait(ms)
    const two = await openWindow({ name }, false)
    await wait(200)
    expect(one.name).toBe(name)
    expect(two.name).not.toBe(name)
  })

  it('loaded again on its own keeps what it was', async () => {
    const one = await openWindow()
    await opened(one, 'S1')
    const again = await one.reload()
    expect(again.self).toBe(one.self)
    expect(again.shown).toEqual(['S1'])
  })
})

describe('the record of a window', () => {
  const key = (id: string, group = G) => `alweice-hub-win.${group}.${id}`
  const layoutOf = (...tabs: Tab[]): Layout => ({
    root: { kind: 'part', id: 'a1', tabs, active: null },
    current: 'a1',
  })
  const record = (...tabs: Tab[]) => ({ v: 1 as const, layout: layoutOf(...tabs), bounds: null, at: 1 })
  const put = (id: string, r: unknown, group = G) => shared.setItem(key(id, group), JSON.stringify(r))
  const main = () => openWindow({ name: `alweice.${G}.main` })

  it('follows its tabs, its place and its page', async () => {
    const w = await main()
    const at = Date.now()
    expect(w.record).toEqual({
      v: 1,
      layout: w.layout.value,
      bounds: { x: 10, y: 20, width: 1280, height: 720 },
      at,
    })
    await wait(100)
    await opened(w, 'S1')
    expect(w.record).toMatchObject({ layout: w.layout.value, at: at + 100 })
    expect(w.groupRecords().get('main')).toEqual(w.record)

    for (const [event, screenX] of [['resize', 30], ['blur', 40]] as const) {
      w.ctx.bounds.screenX = screenX
      await w.fire(event)
      expect(w.record.bounds.x).toBe(screenX)
    }
    w.ctx.bounds.screenX = 50
    await wait(2000)
    expect(w.record.bounds.x).toBe(50)
    const { at: before } = w.record
    await wait(4000)
    expect(w.record.at).toBe(before)

    w.ctx.bounds.screenX = 60
    await w.fire('pagehide')
    expect(w.record).toMatchObject({ left: Date.now(), bounds: { x: 60 } })
    // Kept by the browser and shown again as it was.
    await w.fire('pageshow', { persisted: true })
    expect(w.record.left).toBeUndefined()
    await wait(50)
    const again = await w.reload()
    expect(again.leftBefore()).toBe(Date.now() - 200)
    expect(again.record.left).toBeUndefined()
    expect(again.record.layout).toEqual(again.layout.value)
  })

  it('keeps what another window put there for it to ask for', async () => {
    const want = { from: 'main', key: 'k', tab: conversation('S1'), nonce: 'n' }
    put(ID, { ...record(), want, waiting: true })
    const w = await openWindow({ name: `alweice.${G}.${ID}`, path: '/sessions/S2' })
    expect(w.record).toMatchObject({ want, layout: w.layout.value })
    expect(w.record.waiting).toBeUndefined()
    expect(w.myWant()).toEqual(want)
    await w.go(w.clearWant)
    expect(w.myWant()).toBeNull()
    expect(w.record.want).toBeUndefined()
  })

  it('is written again when another window took it away', async () => {
    const w = await main()
    shared.removeItem(key('main'))
    await wait(2000)
    expect(w.record).not.toBeNull()
  })

  it("is where a detached window starts from without tabs of its own", async () => {
    put(ID, record(conversation('S1')))
    const other = { 'alweice-hub-tabs': JSON.stringify({ v: 2, layout: layoutOf(), window: `${G}.main` }) }
    const w = await openWindow({ name: `alweice.${G}.${ID}`, storage: other })
    expect(w.shown).toEqual(['S1'])
    put(ID, { ...record(conversation('S3')), v: 2 })
    localStorage.setItem('alweice-hub-tabs-last', JSON.stringify({ tabs: [conversation('S9')] }))
    const bare = await openWindow({ name: `alweice.${G}.${'d'.repeat(32)}`, path: '/sessions/S2' })
    expect(bare.shown).toEqual(['S2'])
  })

  it("is not the duplicated window's to write", async () => {
    const one = await main()
    await opened(one, 'S1')
    const before = one.record
    const two = await openWindow({ storage: one.storage })
    expect(one.record).toEqual(before)
    expect(two.record.layout).toEqual(two.layout.value)
  })

  it('tells which other window has a tab', async () => {
    const w = await main()
    await opened(w, 'S1')
    const of = (tab: Tab) => w.run(() => w.whereIs(w.tabKey(tab)))
    put(ID, record(conversation('S2'), file('C:\\Work\\A.txt')))
    put('c'.repeat(32), { ...record(conversation('S3')), waiting: true })
    put(ID, record(conversation('S4')), 'e'.repeat(32))
    expect(of(conversation('S2'))).toBe(ID)
    for (const id of ['S1', 'S3', 'S4', 'S5']) expect(of(conversation(id))).toBeNull()
    expect(of(file('C:\\Work\\A.txt'))).toBe(ID)
    w.machinesState.localOs = 'windows'
    expect(of(file('c:/work/a.TXT'))).toBe(ID)
    w.machinesState.localOs = 'linux'
    expect(of(file('c:/work/a.TXT'))).toBeNull()
  })

  it('that cannot be read is not there', async () => {
    const w = await main()
    const bad = [{ ...record(), v: 2 }, { ...record(), layout: { root: 1 } }, { ...record(), at: 'x' }]
    bad.forEach((r, i) => put(String(i).repeat(32), r))
    shared.setItem(key('9'.repeat(32)), '{not json')
    put(ID, { ...record(), bounds: { x: 1 }, left: 'x', want: { from: 1 } })
    const found = w.groupRecords()
    expect([...found.keys()]).toEqual(['main', ID])
    expect(found.get(ID)).toEqual(record())
  })

  it('that changes is heard of in its group only', async () => {
    const w = await main()
    const fn = vi.fn()
    const stop = w.run(() => w.onRecords(fn))
    put(ID, record(), 'e'.repeat(32))
    shared.setItem('alweice-hub-sidebar', '{}')
    expect(fn).not.toHaveBeenCalled()
    put(ID, record())
    shared.removeItem(key(ID))
    expect(fn).toHaveBeenCalledTimes(2)
    w.run(stop)
    put(ID, record())
    expect(fn).toHaveBeenCalledTimes(2)
  })

  it('that cannot be written leaves the window as it is', async () => {
    shared.refuses = true
    const w = await openWindow()
    await opened(w, 'S1')
    await w.fire('pagehide')
    await w.fire('pageshow', { persisted: true })
    await wait(3000)
    w.run(() => {
      w.dropRecord(ID)
      w.putRecord(ID, record())
      expect(w.whereIs(w.tabKey(conversation('S1')))).toBeNull()
      expect(w.groupRecords().size).toBe(0)
    })
    expect(w.shown).toEqual(['S1'])
    expect((await w.reload()).shown).toEqual(['S1'])
  })
})

describe('a new main window', () => {
  const asked = () => {
    const post = vi.spyOn(FakeBroadcastChannel.prototype, 'postMessage')
    return () => post.mock.calls.some(([m]) => (m as { type?: string }).type === 'mains')
  }

  it('has no tabs while there is another main window, of whatever group', async () => {
    const one = await openWindow()
    await opened(one, 'S1', 'S2')
    const two = await openWindow()
    expect(two.shown).toEqual([])
    expect(two.router.currentRoute.value.path).toBe('/')
    const three = await openWindow({ path: '/sessions/S3' })
    expect(three.shown).toEqual(['S3'])
    expect(one.shown).toEqual(['S1', 'S2'])
    // Nothing opened in them yet: a new one starts from the tabs of the first all the same.
    expect(last().tabs).toEqual([conversation('S1'), conversation('S2')])

    expect((await two.reload()).shown).toEqual([])
  })

  it('starts from the tabs changed last once there is none, detached ones aside', async () => {
    const one = await openWindow()
    await opened(one, 'S1', 'S2')
    await openWindow({ name: `alweice.${G}.${ID}`, path: '/sessions/S1' })
    await one.close()
    const two = await openWindow({}, false)
    expect(two.shown).toEqual([])
    await wait(199)
    expect(two.shown).toEqual([])
    await wait(1)
    expect(two.shown).toEqual(['S1', 'S2'])
    expect(two.router.currentRoute.value.path).toBe('/sessions/S2')
  })

  it('loaded again asks nobody and waits for nobody', async () => {
    const one = await openWindow()
    await openWindow()
    await opened(one, 'S1')
    const mains = asked()
    const again = await one.reload({}, false)
    expect(again.shown).toEqual(['S1'])
    await wait(200)
    expect(again.shown).toEqual(['S1'])
    expect(mains()).toBe(false)
  })

  it('and another loaded meanwhile: the later one has no tabs', async () => {
    const before = await openWindow()
    await opened(before, 'S1')
    await before.close()
    const one = await openWindow({}, false)
    await wait(50)
    const two = await openWindow({}, false)
    await wait(200)
    expect(one.shown).toEqual(['S1'])
    expect(two.shown).toEqual([])
  })

  it('asked by one that loads at the same time answers only when it was first', async () => {
    const from = new FakeBroadcastChannel('alweice-windows')
    const answers = vi.fn()
    from.onmessage = ({ data }) => data.type === 'i-am' && answers()
    await openWindow({}, false)
    const mains = { v: 1, type: 'mains', group: G, ask: 'q' }
    from.postMessage({ ...mains, loaded: { at: Date.now() - 1, nonce: 'a' } })
    from.postMessage({ ...mains, loaded: { at: Date.now(), nonce: '' } })
    from.postMessage({ ...mains, loaded: 'now' })
    expect(answers).not.toHaveBeenCalled()
    from.postMessage({ ...mains, loaded: { at: Date.now(), nonce: 'z' } })
    from.postMessage({ ...mains, loaded: { at: Date.now() + 1, nonce: '' } })
    expect(answers).toHaveBeenCalledTimes(2)
  })
})

describe('messages', () => {
  it('ignores what is of another version, group or window, or has another shape', async () => {
    const one = await openWindow({ name: `alweice.${G}.main` })
    const heard = vi.fn()
    one.onMessage('test', heard)
    const from = new FakeBroadcastChannel('alweice-windows')
    const answers = vi.fn()
    from.onmessage = answers
    const good = { v: 1, type: 'test', group: G }
    for (const m of [null, 5, 'x', { ...good, v: 2 }, { ...good, group: ID }, { ...good, to: ID }]) {
      from.postMessage(m)
    }
    expect(heard).not.toHaveBeenCalled()
    from.postMessage({ ...good, to: 'main' })
    from.postMessage(good)
    expect(heard).toHaveBeenCalledTimes(2)

    const ask = { v: 1, type: 'who-is', ask: 'q', group: G, id: 'main' }
    for (const m of [{ ...ask, ask: 1 }, { ...ask, id: ID }, { ...ask, loaded: 7 }, { ...ask, v: 2 }]) {
      from.postMessage(m)
    }
    expect(answers).not.toHaveBeenCalled()
    from.postMessage(ask)
    expect(answers.mock.lastCall![0].data).toMatchObject({ v: 1, type: 'i-am', ask: 'q' })
  })

  it('finds out whether a window is open', async () => {
    const one = await openWindow({ name: `alweice.${G}.main` })
    const two = await openWindow({ name: `alweice.${G}.${ID}` })
    const other = await openWindow()
    const answers: unknown[] = []
    const ask = (w: Win, ...args: Parameters<Win['isOpen']>) =>
      w.run(() => void w.isOpen(...args).then((x) => answers.push(x)))
    ask(two, 'main')
    ask(other, ID, { group: G })
    await arrive()
    expect(answers).toEqual([true, true])
    ask(one, 'c'.repeat(32))
    await wait(200)
    expect(answers).toEqual([true, true, false])
  })
})

describe('signing out', () => {
  const records = () => [...shared.map.keys()].filter((k) => k.startsWith('alweice-hub-win.'))
  const signOut = (w: Win) => w.go(() => (w.session.signedIn = false))
  const both = async (more: Opening = {}) => {
    const main = await openWindow({ name: `alweice.${G}.main`, path: '/sessions/S2' })
    const name = `alweice.${G}.${ID}`
    const one = await openWindow({ name, opener: main.ref, path: '/sessions/S1', ...more })
    return { main, one }
  }

  it('forgets every window, and closes the detached ones', async () => {
    const { main, one } = await both()
    // Of a window that crashed, in another group.
    shared.setItem(`alweice-hub-win.${'e'.repeat(32)}.main`, '{}')
    expect(records()).toHaveLength(3)
    await signOut(main)
    expect(records()).toEqual([])
    expect(main.shown).toEqual([])
    await signOut(one)
    expect(one.ctx.close).toHaveBeenCalledTimes(1)
    expect(main.ctx.close).not.toHaveBeenCalled()
    for (const event of ['resize', 'blur', 'pagehide']) {
      main.ctx.bounds.screenX++
      await main.fire(event)
    }
    await main.fire('pageshow', { persisted: true })
    await wait(5000)
    expect(records()).toEqual([])

    await main.go(() => (main.session.signedIn = true))
    expect(main.shown).toEqual([])
    expect(main.record.layout).toEqual(main.layout.value)
    await opened(main, 'S3')
    expect(main.record.layout).toEqual(main.layout.value)
    expect(records()).toHaveLength(1)
  })

  it('leaves a detached window that cannot be closed at the sign-in page', async () => {
    const { main, one } = await both({ closable: false })
    await signOut(main)
    await signOut(one)
    await wait(5000)
    expect(one.ctx.close).toHaveBeenCalledTimes(1)
    expect(one.me.value).toEqual({ group: G, id: ID, main: false })
    expect(records()).toEqual([])
  })

  it.each(['a request', 'the event socket'])('by the core, as %s says, is the same', async (how) => {
    const { one } = await both()
    if (how === 'a request') {
      answer('GET /api/sessions', error(401, 'UNAUTHORIZED', ''))
      await one.go(() => void one.listSessions().catch(() => {}))
    } else {
      await one.go(() => one.startEvents(0, 'R'))
      await one.go(() => lastSocket().serverClose(4401))
    }
    expect(one.session.signedIn).toBe(false)
    expect(records()).toEqual([])
    expect(one.ctx.close).toHaveBeenCalledTimes(1)
  })
})
