// When a Hub window closes by itself (PRD-42): a detached one with its main window or without
// tabs, and what the main window clears away after one the user closed.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { answer, later, useFakeCore } from './harness'
import {
  arrive,
  blanks,
  conversation,
  fakeWindows,
  forgetWindows,
  type Opening,
  openWindow,
  type Ref,
  shared,
  wait,
  type Win,
} from './windows-helpers'

useFakeCore()

beforeEach(fakeWindows)
afterEach(forgetWindows)

const G = 'a'.repeat(32)
const ID = 'b'.repeat(32)
const OTHER = 'c'.repeat(32)
const recordKey = (id: string) => `alweice-hub-win.${G}.${id}`

const openMain = () => openWindow({ name: `alweice.${G}.main` })
/** A detached window with a tab, opened from `from`. */
const detach = (from: { ref: Ref } | null, more: Opening = {}) =>
  openWindow({ name: `alweice.${G}.${ID}`, opener: from?.ref, path: '/sessions/S1', ...more })
const closed = (w: Win) => w.ctx.close.mock.calls.length

describe('the main window is closed', () => {
  it('and the detached ones with it, also one opened from another', async () => {
    const main = await openMain()
    const one = await detach(main)
    const two = await detach(one, { name: `alweice.${G}.${OTHER}` })
    const elsewhere = await openWindow()
    await wait(10_000)
    expect([one, two].map(closed)).toEqual([0, 0])
    await main.close()
    await wait(1000)
    expect([one, two].map(closed)).toEqual([1, 1])
    expect(closed(elsewhere)).toBe(0)
    expect(two.ctx.open).not.toHaveBeenCalled()
  })

  it('also right after a detached one was loaded', async () => {
    const main = await openMain()
    const one = await openWindow({ name: `alweice.${G}.${ID}`, opener: main.ref, path: '/sessions/S1' }, false)
    await main.close()
    one.ctx.opener = null
    await wait(1200)
    expect(closed(one)).toBe(1)
  })

  it('is seen 0.3, 1 and 3 seconds after its page was left', async () => {
    const main = await openMain()
    const one = await detach(main)
    // As in a window in the background, where the look of every second is late.
    let looks = 0
    const ref = main.ref as { closed: boolean }
    Object.defineProperty(ref, 'closed', { get: () => (looks++, false) })
    await wait(1000 - (Date.now() % 1000))
    const every = async (ms: number) => {
      looks = 0
      await wait(ms)
      return looks
    }
    const before = await every(3000)
    await main.fire('pagehide')
    expect(await every(3000)).toBe(before + 3)
    expect(closed(one)).toBe(0)
  })

  it('but not when it only loads its page again, however long that takes', async () => {
    const main = await openMain()
    const one = await detach(main)
    const again = await main.reload({}, true, 8000)
    await wait(10_000)
    expect(closed(one)).toBe(0)
    await again.close()
    await wait(1000)
    expect(closed(one)).toBe(1)
  })

  it('when it shows another site, which refuses twice in a row', async () => {
    const main = await openMain()
    const one = await detach(main)
    let refusals = 1
    Object.defineProperty(main.ref, 'location', {
      get() {
        if (refusals-- > 0) throw new DOMException('no', 'SecurityError')
        return { href: 'http://hub/' }
      },
    })
    await wait(5000)
    expect(closed(one)).toBe(0)
    refusals = 2
    await wait(1000)
    expect(closed(one)).toBe(0)
    await wait(1000)
    expect(closed(one)).toBe(1)
  })

  it('and without an opener its name finds it', async () => {
    const main = await openMain()
    const one = await detach(null)
    expect(one.ctx.open.mock.calls).toEqual([['', `alweice.${G}.main`]])
    expect(one.ctx.hubMain).toBe(main.ref)
    await wait(20_000)
    expect(one.ctx.open).toHaveBeenCalledTimes(1)
    await main.close()
    await wait(1000)
    expect(closed(one)).toBe(1)
  })

  it('and an opener that is of another group by now, or shows another site, is none', async () => {
    const main = await openMain()
    const other = await openWindow()
    const one = await detach(other)
    expect(one.ctx.hubMain).toBe(main.ref)
    const away = {
      get __hubMain() {
        throw new DOMException('no', 'SecurityError')
      },
    } as unknown as Ref
    const two = await detach({ ref: away }, { name: `alweice.${G}.${OTHER}` })
    expect(two.ctx.hubMain).toBe(main.ref)
  })

  it('without a reference it is asked every 5 seconds, and is closed after 3 silences', async () => {
    const main = await openMain()
    // The browser opens a new window for the name.
    const one = await openWindow({ name: `alweice.${G}.${ID}`, path: '/sessions/S1' }, false)
    one.ctx.open.mockImplementation(() => {
      const blank = { closed: false, name: '', location: { href: 'about:blank' }, close: vi.fn() }
      blanks.push(blank)
      return blank
    })
    await wait(200)
    expect(blanks).toHaveLength(1)
    expect(blanks[0]!.close).toHaveBeenCalledTimes(1)
    expect(one.ctx.hubMain).toBeUndefined()
    await wait(30_000)
    expect(closed(one)).toBe(0)
    expect(blanks).toHaveLength(1)

    // Two silences while its page loads again, then it answers.
    const back = await main.reload({}, true, 11_000)
    await wait(20_000)
    expect(closed(one)).toBe(0)
    await back.close()
    await wait(10_000)
    expect(closed(one)).toBe(0)
    await wait(5300)
    expect(closed(one)).toBe(1)
  })

  it('and one that cannot be closed is a main window with its tabs from then on', async () => {
    const main = await openMain()
    const one = await detach(main, { closable: false })
    expect(shared.getItem(recordKey(ID))).not.toBeNull()
    await main.close()
    await wait(1000)
    expect(one.me.value!.main).toBe(false)
    await wait(1000)
    expect(one.me.value).toMatchObject({ id: 'main', main: true })
    expect(one.me.value!.group).not.toBe(G)
    expect(one.name).toBe(`alweice.${one.self}`)
    expect(one.shown).toEqual(['S1'])
    expect(one.record.layout).toEqual(one.layout.value)
    expect(shared.getItem(recordKey(ID))).toBeNull()
    expect(one.ref.__hubMain).toBe(one.ref)
    await wait(20_000)
    expect(closed(one)).toBe(1)
    expect((await one.reload()).shown).toEqual(['S1'])
  })
})

describe('a window without tabs', () => {
  const take = (w: Win, id = 'S1') => w.go(() => void w.takeTab(w.tabKey(conversation(id))))

  it('closes when it is a detached one', async () => {
    const main = await openMain()
    const one = await detach(main)
    await one.go(() => one.openSession('local', 'S2'))
    await take(one)
    expect(closed(one)).toBe(0)
    await take(one, 'S2')
    expect(closed(one)).toBe(1)
    await main.go(() => main.openSession('local', 'S1'))
    await take(main)
    await wait(5000)
    expect(closed(main)).toBe(0)
  })

  it('stays while a tab is on its way to it', async () => {
    const one = await detach(await openMain())
    const free = [one.run(one.holdClose), one.run(one.holdClose)]
    await take(one)
    await one.go(free[0]!)
    await one.go(free[0]!)
    expect(closed(one)).toBe(0)
    await one.go(free[1]!)
    expect(closed(one)).toBe(1)
  })

  it('stays while it is still to ask another window for a tab', async () => {
    const want = { from: 'main', key: 'k', tab: conversation('S1'), nonce: 'n' }
    const main = await openMain()
    const layout = { root: { kind: 'part', id: 'a1', tabs: [], active: null }, current: 'a1' }
    const record = { v: 1, layout, bounds: null, at: 1, want }
    shared.setItem(recordKey(ID), JSON.stringify(record))
    const one = await detach(main, { path: '/' })
    await wait(5000)
    expect(closed(one)).toBe(0)
    await one.go(one.clearWant)
    expect(closed(one)).toBe(1)
  })

  it("stays while its address's file is being found", async () => {
    const link = later()
    answer('POST /api/files/link/resolve', link.reply)
    const one = await detach(await openMain(), { path: '/files/code' })
    expect(one.fileLinkState.state).toBe('resolving')
    expect(closed(one)).toBe(0)
    link.give({ status: 404, body: { error: { code: 'NOT_FOUND', message: '' } } })
    await arrive()
    expect(one.fileLinkState.state).toBe('gone')
    expect(closed(one)).toBe(1)
  })

  it('stays while it is locked', async () => {
    const one = await detach(await openMain())
    one.lockState.locked = true
    await take(one)
    expect(closed(one)).toBe(0)
    await one.go(() => (one.lockState.locked = false))
    expect(closed(one)).toBe(1)
  })
})

describe('a detached window the user closed', () => {
  it('has no record 3 seconds later', async () => {
    await openMain()
    const one = await detach(null)
    await one.close()
    expect(JSON.parse(shared.getItem(recordKey(ID))!).left).toBe(Date.now())
    await wait(3000)
    expect(shared.getItem(recordKey(ID))).not.toBeNull()
    await wait(200)
    expect(shared.getItem(recordKey(ID))).toBeNull()
  })

  it('and keeps it when it only loaded its page again, or answers', async () => {
    await openMain()
    const one = await detach(null)
    const again = await one.reload()
    await wait(5000)
    expect(again.record.left).toBeUndefined()
    // Its page was left, and it still answers.
    await again.fire('pagehide')
    await wait(5000)
    expect(again.record).not.toBeNull()
  })

  it('before the main window was loaded keeps it, too', async () => {
    const main = await openMain()
    const one = await detach(null)
    await main.close()
    await one.close()
    await openMain()
    await wait(10_000)
    expect(shared.getItem(recordKey(ID))).not.toBeNull()
  })
})
