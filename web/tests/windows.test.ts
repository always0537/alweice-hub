// What the Hub windows of one browser know of each other (PRD-42): which window each is, the
// records of their tabs, where a new one starts, and signing out.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { arrive as arriveKept, fakeBrowser, keep, kept } from './edit-windows-helpers'
import { FakeBroadcastChannel, setTouchPrimary, useFakeCore } from './harness'
import {
  arrive,
  conversation,
  file,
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
