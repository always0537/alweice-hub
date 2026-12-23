// Opening a detached window and bringing one to the front (PRD-42 I8), as far as it goes without a
// real browser: the record, the name, where it opens, and what is made of what the browser gives.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useFakeCore } from './harness'
import {
  blanks,
  fakeWindows,
  forgetWindows,
  openWindow,
  shared,
  wait,
  type Win,
} from './windows-helpers'

useFakeCore()

beforeEach(fakeWindows)
afterEach(forgetWindows)

const G = 'a'.repeat(32)
const ID = 'b'.repeat(32)
const kept = (id = ID) => JSON.parse(shared.getItem(`alweice-hub-win.${G}.${id}`) ?? 'null')
const layout = { root: { kind: 'part' as const, id: 'a1', tabs: [], active: null }, current: 'a1' }
const bounds = { x: -1200, y: 40, width: 900, height: 600 }

const openMain = () => openWindow({ name: `alweice.${G}.main` })
const openDetached = () => openWindow({ name: `alweice.${G}.${ID}`, path: '/sessions/S1' })
/** The browser gives `found` for any name. */
const gives = (w: Win, found: object | null) => w.ctx.open.mockImplementation(() => found)

describe('openWindow', () => {
  it('a new one: its record is there first, then the window, which loads the Hub (V1)', async () => {
    const main = await openMain()
    let before: unknown
    const { open } = main.ctx
    const real = open.getMockImplementation() as (...args: unknown[]) => unknown
    open.mockImplementation((...args: unknown[]) => {
      before = kept((args[1] as string).split('.')[2])
      return real(...args)
    })
    expect(main.run(() => main.openWindow({ layout, bounds }))).toBe(true)
    expect(open).toHaveBeenCalledTimes(1)
    const [url, name, features] = open.mock.calls[0] as string[]
    expect(url).toBe('')
    expect(name).toMatch(new RegExp(`^alweice\\.${G}\\.[0-9a-f]{32}$`))
    expect(features).toMatch(/^popup,/)
    expect(before).toEqual({ v: 1, at: Date.now(), layout, bounds })
    expect(blanks[0]!.location.replace).toHaveBeenCalledExactlyOnceWith('/')
  })

  it('one that is open already is not loaded again (V2)', async () => {
    const main = await openMain()
    const replace = vi.fn()
    gives(main, { location: { href: 'http://hub/sessions/S1', replace } })
    expect(main.run(() => main.openWindow({ layout, bounds: null }, ID))).toBe(true)
    expect(main.ctx.open.mock.calls[0]![1]).toBe(`alweice.${G}.${ID}`)
    expect(replace).not.toHaveBeenCalled()
  })

  it.each([
    ['where its bounds say', bounds, 'popup,left=-1200,top=40,width=900,height=600'],
    ['without bounds as big as this one, a little beside it', null, 'popup,left=40,top=50,width=1280,height=720'],
  ])('%s (V3)', async (_, at, features) => {
    const main = await openMain()
    main.run(() => main.openWindow({ layout, bounds: at }))
    expect(main.ctx.open.mock.calls[0]![2]).toBe(features)
  })

  it('blocked: the record of a new one goes, that of a known one stays (V4)', async () => {
    const main = await openMain()
    gives(main, null)
    expect(main.run(() => main.openWindow({ layout, bounds }))).toBe(false)
    expect([...main.run(() => main.groupRecords()).keys()]).toEqual(['main'])
    expect(main.run(() => main.openWindow({ layout, bounds }, ID))).toBe(false)
    expect(kept()).toMatchObject({ layout, bounds })
  })
})

describe('bringToFront', () => {
  async function bring(w: Win): Promise<boolean> {
    const asked = w.run(() => w.bringToFront(ID))
    await wait(200)
    return asked
  }

  it('one that answers (V5)', async () => {
    const main = await openMain()
    const one = await openDetached()
    expect(await bring(main)).toBe(true)
    expect(main.ctx.open.mock.calls).toEqual([['', `alweice.${G}.${ID}`]])
    expect(one.ref.focus).toHaveBeenCalledTimes(1)
  })

  it('one that is silent, but there; it may show another site (V5)', async () => {
    const main = await openMain()
    const focus = vi.fn()
    const away = () => {
      throw new DOMException('no', 'SecurityError')
    }
    for (const location of [{ value: { href: 'http://hub/' } }, { get: away }]) {
      focus.mockClear()
      gives(main, Object.defineProperty({ focus }, 'location', location))
      expect(await bring(main)).toBe(true)
      expect(focus).toHaveBeenCalledTimes(1)
    }
  })

  it('one that is gone: what the browser opened instead is closed, and its record goes (V6)', async () => {
    const main = await openMain()
    main.run(() => main.putRecord(ID, { v: 1, at: 1, layout, bounds }))
    expect(await bring(main)).toBe(false)
    expect(blanks).toHaveLength(1)
    expect(blanks[0]!.close).toHaveBeenCalledTimes(1)
    expect(kept()).toBeNull()
  })

  it('one that answers and is not found by its name keeps its record (V6)', async () => {
    const main = await openMain()
    await openDetached()
    const close = vi.fn()
    gives(main, { location: { href: 'about:blank' }, close })
    expect(await bring(main)).toBe(false)
    expect(close).toHaveBeenCalledTimes(1)
    expect(kept()).not.toBeNull()
  })

  it('blocked: its record stays (V6)', async () => {
    const main = await openMain()
    main.run(() => main.putRecord(ID, { v: 1, at: 1, layout, bounds }))
    gives(main, null)
    expect(await bring(main)).toBe(false)
    expect(kept()).not.toBeNull()
  })
})
