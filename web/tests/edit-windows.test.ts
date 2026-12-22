// Several Hub windows of one browser (PRD-40 decision 25): each keeps its own unsaved words, told
// apart by an id of its own.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetKeepalive } from '../src/files/edit/api'
import { type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import {
  arrive,
  closeWindows,
  fakeBrowser,
  kept,
  openWindow,
  PATH,
  wait,
  type Win,
} from './edit-windows-helpers'
import { answer, FakeBroadcastChannel, state, useFakeCore } from './harness'

useFakeCore()

let file: FakeFile

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
  file = fakeFile(PATH, 'ab')
})
afterEach(() => {
  closeWindows()
  vi.restoreAllMocks()
})

const idOf = (w: Win) => w.storage()['alweice-window']
const keys = async () => [...(await kept()).keys()].sort()
const recordOf = (id: string | undefined, path = PATH) => `${id} local ${path}`

/** Types `text` into the file in window `w`; it cannot be saved. */
async function stuck(w: Win, text: string) {
  file.failSaves('DISK_FULL', 507)
  const doc = await w.opened()
  typeAtEnd(doc, text)
  await wait(1000)
  return doc
}

describe('the id of a window', () => {
  it('is made once, and is the same when the page is loaded again', async () => {
    const one = await openWindow(PATH)
    await one.start()
    const id = idOf(one)
    expect(id).toMatch(/^[0-9a-f]{32}$/)
    await stuck(one, 'c')
    expect(await keys()).toEqual([recordOf(id)])

    const again = await one.reload(PATH)
    await again.start()
    expect(idOf(again)).toBe(id)
    expect(again.editOf('local', PATH)!.text()).toBe('abc')

    const other = await openWindow()
    await other.start()
    expect(idOf(other)).not.toBe(id)
  })

  it('a new window asks nobody and waits for nobody', async () => {
    const post = vi.spyOn(FakeBroadcastChannel.prototype, 'postMessage')
    const one = await openWindow(PATH)
    await one.start(0)
    expect((await one.opened()).phase).toBe('ready')
    expect(post).not.toHaveBeenCalled()
  })

  it('without sessionStorage typing and saving go on', async () => {
    const one = await openWindow(PATH)
    const refuse = () => {
      throw new DOMException('no', 'SecurityError')
    }
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(refuse)
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(refuse)
    await one.start()
    const doc = await one.opened()
    typeAtEnd(doc, 'c')
    await wait(300)
    expect(await keys()).toHaveLength(1)
    await wait(700)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject({ status: 'saved', notice: null })
    expect(await keys()).toEqual([])
  })

  it('without BroadcastChannel nobody is there', async () => {
    vi.stubGlobal('BroadcastChannel', undefined)
    const one = await openWindow(PATH)
    await one.start()
    await stuck(one, 'c')
    const again = await one.reload(PATH)
    await again.start(0)
    expect(idOf(again)).toBe(idOf(one))
    expect(again.editOf('local', PATH)!.text()).toBe('abc')
  })
})

describe('a tab that was duplicated', () => {
  it('takes a new id, and each keeps its own words', async () => {
    const one = await openWindow(PATH)
    await one.start()
    const id = idOf(one)
    await stuck(one, 'c')
    // Locked, it still answers.
    one.lockState.locked = true
    const two = await one.duplicate(PATH)
    await two.start()
    expect(idOf(two)).not.toBe(id)
    one.lockState.locked = false
    await arrive()

    const doc = await two.opened()
    expect(doc.text()).toBe('ab')
    await stuck(two, 'z')
    expect(await keys()).toEqual([recordOf(id), recordOf(idOf(two))].sort())
    doc.discard()
    await arrive()
    expect(await keys()).toEqual([recordOf(id)])
    expect(one.editOf('local', PATH)!.text()).toBe('abc')

    // And keeps that one.
    const again = await two.reload()
    await again.start()
    expect(idOf(again)).toBe(idOf(two))
  })

  for (const sameTime of [true, false]) {
    it(`both loaded together${sameTime ? ' at the same time' : ''}: only one takes a new id`, async () => {
      const before = await openWindow()
      await before.start()
      const id = idOf(before)
      const one = await before.reload()
      const two = await before.duplicate()
      const settling = [one.startEdits()]
      if (!sameTime) await vi.advanceTimersByTimeAsync(50)
      settling.push(two.startEdits())
      await wait(200)
      await Promise.all(settling)
      for (const w of [one, two]) {
        w.setTabs([PATH])
        await stuck(w, 'c')
      }
      const ids = (await keys()).map((k) => k.split(' ')[0])
      expect(new Set(ids).size).toBe(2)
      expect(ids).toContain(id)
    })
  }
})
