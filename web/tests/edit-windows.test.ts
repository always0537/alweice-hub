// Several Hub windows of one browser (PRD-40 decision 25): each keeps its own unsaved words, told
// apart by an id of its own.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetKeepalive } from '../src/files/edit/api'
import { type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import {
  arrive,
  closeWindows,
  fakeBrowser,
  keep,
  kept,
  openWindow,
  PATH,
  type Row,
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

describe('a file another window has unsaved words of', () => {
  it('that window open: each has its own', async () => {
    const one = await openWindow(PATH)
    await one.start()
    await stuck(one, 'c')
    const two = await openWindow(PATH)
    await two.start()
    one.lockState.locked = true
    const doc = await two.opened()
    await wait(200)
    expect(doc).toMatchObject({ phase: 'ready', status: null })
    expect(doc.text()).toBe('ab')

    typeAtEnd(doc, 'x')
    await wait(300)
    doc.discard()
    await wait(500)
    expect(await keys()).toEqual([recordOf(idOf(one))])
    file.failSaves(null)
    typeAtEnd(doc, 'z')
    await wait(1500)
    expect(file.text).toBe('abz')
    expect(await keys()).toEqual([recordOf(idOf(one))])
    expect(one.editOf('local', PATH)!.text()).toBe('abc')
  })

  /** Window `one` typed `c` and was closed; `two` opened the file. */
  async function takenOver() {
    const one = await openWindow(PATH)
    await one.start()
    await stuck(one, 'c')
    one.close()
    const two = await openWindow(PATH)
    await two.start()
    const doc = await two.opened()
    expect(doc.phase).toBe('loading')
    await wait(199)
    expect(doc.phase).toBe('loading')
    await wait(1)
    expect(doc.text()).toBe('abc')
    return { one, two, doc }
  }

  it('closed: its words are copied, and stay until the copy is saved', async () => {
    const { one, two, doc } = await takenOver()
    expect(await keys()).toEqual([recordOf(idOf(one)), recordOf(idOf(two))].sort())
    file.failSaves(null)
    typeAtEnd(doc, 'd')
    await wait(1000)
    expect(file.text).toBe('abcd')
    expect((await kept()).get(recordOf(idOf(one)))).toBeDefined()
    // Nothing of the words is in this window's any more.
    expect((await kept()).get(recordOf(idOf(two)))).toMatchObject({ base: null, changes: [] })
    await wait(200)
    expect(await keys()).toEqual([])
  })

  it('discarded, or its tab closed: the same', async () => {
    for (const how of ['discard', 'close']) {
      const { two, doc } = await takenOver()
      if (how === 'discard') doc.discard()
      else two.setTabs([])
      await wait(200)
      expect(await keys()).toEqual([])
      two.close()
    }
  })

  for (const how of ['discarded', 'saved'] as const) {
    for (const next of ['loaded again', 'another window'] as const) {
      it(`${how} and the page gone at once, then ${next}: they do not come back`, async () => {
        const { two, doc } = await takenOver()
        file.failSaves(null)
        if (how === 'discarded') {
          doc.discard()
        } else {
          typeAtEnd(doc, 'd')
          await doc.flush()
        }
        const text = how === 'discarded' ? 'ab' : 'abcd'
        await wait(100)
        two.close()
        const three = next === 'loaded again' ? await two.duplicate(PATH) : await openWindow(PATH)
        await three.start()
        const again = await three.opened()
        await wait(2000)
        expect(again).toMatchObject({ phase: 'ready', notice: null, status: null })
        expect(again.text()).toBe(text)
        expect(file.text).toBe(text)
        expect(await keys()).toEqual([])
      })
    }
  }

  it('settled in a page gone at once, only words there were then go', async () => {
    const { one, two, doc } = await takenOver()
    doc.discard()
    await wait(100)
    two.close()
    const back = await one.duplicate(PATH)
    await back.start()
    typeAtEnd(back.editOf('local', PATH)!, 'new')
    await wait(300)
    back.close()
    const three = await openWindow(PATH)
    await three.start()
    const again = await three.opened()
    await wait(200)
    expect(again.text()).toBe('abcnew')
  })

  /** Freezes the windows opened since there were `from` channels, until the function is called. */
  function freeze(from: number): () => void {
    const frozen = FakeBroadcastChannel.open.slice(from)
    FakeBroadcastChannel.open = FakeBroadcastChannel.open.slice(0, from)
    return () => FakeBroadcastChannel.open.push(...frozen)
  }

  for (const how of ['discarded', 'saved'] as const) {
    it(`only frozen, and typed in since: ${how} here, those words stay`, async () => {
      const before = FakeBroadcastChannel.open.length
      const one = await openWindow(PATH)
      await one.start()
      const source = await stuck(one, 'c')
      const wake = freeze(before)
      const two = await openWindow(PATH)
      await two.start()
      const doc = await two.opened()
      await wait(200)
      expect(doc.text()).toBe('abc')
      const copied = (await kept()).get(recordOf(idOf(one)))!.at
      expect((await kept()).get(recordOf(idOf(two)))).toMatchObject({ fromAt: copied })

      wake()
      typeAtEnd(source, 'new')
      await wait(300)
      // Gone by the time this one asks again.
      one.close()
      if (how === 'saved') file.failSaves(null)
      if (how === 'discarded') doc.discard()
      else expect(await doc.flush()).toBe(true)
      await wait(500)
      expect(await keys()).toEqual([recordOf(idOf(one))])
      two.close()

      const three = await openWindow(PATH)
      await three.start()
      const again = await three.opened()
      await wait(200)
      expect(again.text()).toBe('abcnew')
      if (how === 'saved') expect(again.notice).toEqual({ kind: 'changed' })
    })
  }

  it('a copy of a copy, the first one written since: it stays', async () => {
    const { one, two } = await takenOver()
    await wait(300)
    two.close()
    const three = await openWindow(PATH)
    await three.start()
    const doc = await three.opened()
    await wait(200)
    const row = (await kept()).get(recordOf(idOf(one)))!
    await keep([idOf(one)!, 'local', PATH], { ...row, at: row.at + 1 })
    doc.discard()
    await wait(200)
    expect(await keys()).toEqual([recordOf(idOf(one))])
  })

  it('a copy that does not say what it was copied from: that stays', async () => {
    const { one, two } = await takenOver()
    await wait(300)
    two.close()
    const { fromAt: _, ...row } = (await kept()).get(recordOf(idOf(two)))!
    await keep([idOf(two)!, 'local', PATH], row)
    const again = await two.duplicate(PATH)
    await again.start()
    again.editOf('local', PATH)!.discard()
    await wait(200)
    expect(await keys()).toEqual([recordOf(idOf(one))])
  })

  it('typed in again right after it was settled: those words stay', async () => {
    const { two, doc } = await takenOver()
    doc.discard()
    typeAtEnd(doc, 'z')
    await wait(500)
    expect(await keys()).toEqual([recordOf(idOf(two))])
    doc.discard()
    await wait(200)
    expect(await keys()).toEqual([])
  })

  for (const during of [false, true]) {
    it(`renamed ${during ? 'while it is asked for' : 'before it is opened'}: taken over`, async () => {
      const one = await openWindow(PATH)
      await one.start()
      await stuck(one, 'c')
      one.close()
      const two = await openWindow(PATH)
      await two.start()
      if (during) {
        await two.opened()
        await wait(100)
      }
      file.move('/w/b.txt')
      two.retargetEdits('local', PATH, '/w/b.txt')
      two.setTabs(['/w/b.txt'])
      const doc = await two.opened('/w/b.txt')
      // It may be asked for twice, one after the other.
      for (let i = 0; i < 3; i++) await wait(200)
      expect(doc.text()).toBe('abc')
      expect(await keys()).toEqual(
        [one, two].map((w) => recordOf(idOf(w), '/w/b.txt')).sort(),
      )
    })
  }

  it('back by then: its words stay', async () => {
    const { one, two, doc } = await takenOver()
    const again = await one.duplicate(PATH)
    await again.start()
    expect(again.editOf('local', PATH)!.text()).toBe('abc')
    doc.discard()
    await wait(1000)
    // What this window keeps says only that the copy is settled.
    const all = await kept()
    expect(all.get(recordOf(idOf(one)))!.changes).not.toEqual([])
    expect(all.get(recordOf(idOf(two)))).toMatchObject({ base: null, changes: [] })
  })

  for (const next of ['loaded again', 'another window', 'typed in again'] as const) {
    it(`given up while a third window has words, then ${next}: they do not come back`, async () => {
      const { one, two, doc } = await takenOver()
      // Opened while the second has the file, it starts from the disk.
      const third = await openWindow(PATH)
      await third.start()
      const other = await third.opened()
      await wait(200)
      expect(other.text()).toBe('ab')
      typeAtEnd(other, 'x')
      await wait(300)
      doc.discard()
      await wait(500)
      expect((await kept()).get(recordOf(idOf(one)))).toBeDefined()
      other.discard()
      await wait(500)

      if (next === 'typed in again') {
        typeAtEnd(doc, 'z')
        await wait(300)
        doc.discard()
        await wait(500)
        expect(await keys()).toEqual([])
      }
      two.close()
      third.close()
      const last = next === 'loaded again' ? await two.duplicate(PATH) : await openWindow(PATH)
      await last.start()
      const again = await last.opened()
      await wait(1000)
      expect(again).toMatchObject({ phase: 'ready', status: null })
      expect(again.text()).toBe('ab')
      expect(await keys()).toEqual([])
    })
  }

  for (const [name, from, to] of [
    ['the file', PATH, '/w/b.txt'],
    ['a folder above it', '/w', '/v'],
  ] as const) {
    it(`renamed (${name}) by a window without a tab of it: taken over all the same`, async () => {
      const one = await openWindow(PATH, '/w/s/c.txt', '/x.txt')
      await one.start()
      await stuck(one, 'c')
      for (const [path, text] of [
        ['/w/s/c.txt', 's'],
        ['/x.txt', 'x'],
      ] as const) {
        fakeFile(path, text).failSaves('DISK_FULL', 507)
        typeAtEnd(await one.opened(path), '!')
      }
      await wait(300)
      one.close()

      const two = await openWindow()
      await two.start()
      const path = to === '/v' ? '/v/a.txt' : to
      file.move(path)
      await two.retargetFiles('local', from, to)
      // Opened at once, while the windows are still being asked.
      const doc = await two.opened(path)
      for (let i = 0; i < 3; i++) await wait(200)
      expect(doc.text()).toBe('abc')
      const id = idOf(one)
      expect(await keys()).toEqual(
        [
          recordOf(id, path),
          recordOf(idOf(two), path),
          recordOf(id, to === '/v' ? '/v/s/c.txt' : '/w/s/c.txt'),
          recordOf(id, '/x.txt'),
        ].sort(),
      )
      doc.discard()
      await wait(200)
      expect(await keys()).toHaveLength(2)
    })
  }

  it('given up, the page gone at once, renamed without a tab: they do not come back', async () => {
    const { two, doc } = await takenOver()
    doc.discard()
    await wait(100)
    two.close()
    const three = await openWindow()
    await three.start()
    file.move('/w/b.txt')
    await three.retargetFiles('local', PATH, '/w/b.txt')
    const again = await three.opened('/w/b.txt')
    for (let i = 0; i < 3; i++) await wait(200)
    expect(again.text()).toBe('ab')
    expect(await keys()).toEqual([])
  })

  it('a record without words does not take the place of the words kept at the new path', async () => {
    const row: Row = {
      base: 'b',
      baseHash: 'h',
      encoding: 'utf-8',
      picked: false,
      bom: false,
      eol: 'lf',
      changes: [1, [0, '!']],
      sent: null,
      at: 1,
    }
    await keep(['w9', 'local', PATH], { ...row, base: null, changes: [], from: 'w8', fromAt: 1 })
    await keep(['w9', 'local', '/w/b.txt'], row)
    const one = await openWindow()
    await one.start()
    await one.retargetFiles('local', PATH, '/w/b.txt')
    for (let i = 0; i < 3; i++) await wait(200)
    expect([...(await kept())]).toEqual([['w9 local /w/b.txt', row]])
  })

  it('nothing kept: a rename asks nobody and waits for nothing', async () => {
    const one = await openWindow()
    await one.retargetFiles('local', '/w', '/v')
    await one.start()
    const post = vi.spyOn(FakeBroadcastChannel.prototype, 'postMessage')
    await one.retargetFiles('local', '/w', '/v')
    await arrive()
    expect(post).not.toHaveBeenCalled()
    vi.stubGlobal('indexedDB', undefined)
    const two = await openWindow()
    await two.start()
    await two.retargetFiles('local', '/w', '/v')
    await arrive()
  })

  it('renamed while a third window has words: what the closed one left goes along', async () => {
    const one = await openWindow(PATH)
    await one.start()
    await stuck(one, 'c')
    const two = await openWindow(PATH)
    await two.start()
    await two.opened()
    await wait(200)
    await stuck(two, 'x')
    one.close()
    const three = await openWindow(PATH)
    await three.start()
    file.move('/w/b.txt')
    three.retargetEdits('local', PATH, '/w/b.txt')
    await arrive()
    await wait(200)
    // The one still open moves its own once it hears of it.
    expect(await keys()).toEqual([recordOf(idOf(one), '/w/b.txt'), recordOf(idOf(two))].sort())
    two.retargetEdits('local', PATH, '/w/b.txt')
    await arrive()
    expect(await keys()).toEqual([one, two].map((w) => recordOf(idOf(w), '/w/b.txt')).sort())
  })

  it('loaded again in between, both still go', async () => {
    const { two } = await takenOver()
    const again = await two.reload(PATH)
    await again.start()
    again.editOf('local', PATH)!.discard()
    await wait(200)
    expect(await keys()).toEqual([])
  })

  it('a copy of a copy: all go', async () => {
    const { two } = await takenOver()
    await wait(300)
    two.close()
    const three = await openWindow(PATH)
    await three.start()
    const doc = await three.opened()
    await wait(200)
    expect(await keys()).toHaveLength(3)
    doc.discard()
    await wait(200)
    expect(await keys()).toEqual([])
  })

  it('renamed in between, both still go', async () => {
    const { one, two, doc } = await takenOver()
    file.move('/w/b.txt')
    two.retargetEdits('local', PATH, '/w/b.txt')
    two.setTabs(['/w/b.txt'])
    await arrive()
    const moved = [one, two].map((w) => recordOf(idOf(w), '/w/b.txt'))
    expect(await keys()).toEqual(moved.sort())
    doc.discard()
    await wait(200)
    expect(await keys()).toEqual([])
  })

  it('copied from each other, renamed only in case: it ends', async () => {
    const from = 'C:\\w\\a.txt'
    const to = 'C:\\w\\A.txt'
    file = fakeFile(from, 'ab')
    const one = await openWindow(from)
    one.machinesState.localOs = 'windows'
    await one.start()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(await one.opened(from), 'c')
    await wait(300)
    const [[key, row]] = [...(await kept())] as [[string, Row]]
    expect(key).toBe(recordOf(idOf(one), from))
    await keep(['other', 'local', from], { ...row, from: idOf(one), fromAt: row.at })
    await keep([idOf(one)!, 'local', from], { ...row, from: 'other', fromAt: row.at })
    const put = vi.spyOn(IDBObjectStore.prototype, 'put')
    file.move(to)
    one.retargetEdits('local', from, to)
    one.setTabs([to])
    await arrive()
    expect(put).toHaveBeenCalledTimes(2)
    expect(await keys()).toEqual([recordOf(idOf(one), to), recordOf('other', to)].sort())
  })

  it('spelled otherwise there, it is the same file', async () => {
    const windows = 'C:\\w\\a.txt'
    file = fakeFile(windows, 'ab')
    const one = await openWindow(windows)
    one.machinesState.localOs = 'windows'
    await one.start()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(await one.opened(windows), 'c')
    await wait(1000)
    one.close()
    const other = 'c:\\W\\A.txt'
    fakeFile(other, 'ab').failSaves('DISK_FULL', 507)
    const two = await openWindow(other)
    two.machinesState.localOs = 'windows'
    await two.start()
    const doc = await two.opened(other)
    await wait(200)
    expect(doc.text()).toBe('abc')
    doc.discard()
    await wait(200)
    expect(await keys()).toEqual([])
  })

  it('closed again while it is asked for: nothing is copied', async () => {
    const one = await openWindow(PATH)
    await one.start()
    await stuck(one, 'c')
    one.close()
    const two = await openWindow(PATH)
    await two.start()
    await two.opened()
    two.setTabs([])
    await wait(500)
    expect(two.editOf('local', PATH)).toBeNull()
    expect(await keys()).toEqual([recordOf(idOf(one))])
  })

  it('left by several, the newest is taken and the others stay', async () => {
    const words = ['x', 'newest', 'z']
    const all = [await openWindow(PATH), await openWindow(PATH), await openWindow(PATH)]
    for (const w of all) {
      await w.start()
      await w.opened()
    }
    // Typed in another order than the ids have.
    for (const i of [0, 2, 1]) await stuck(all[i]!, words[i]!)
    for (const w of all) w.close()
    const last = await openWindow(PATH)
    await last.start()
    const doc = await last.opened()
    await wait(200)
    expect(doc.text()).toBe('abnewest')
    expect(await keys()).toHaveLength(4)
    doc.discard()
    await wait(200)
    expect(await keys()).toEqual([recordOf(idOf(all[0]!)), recordOf(idOf(all[2]!))].sort())
  })

  it('none has: opening does not wait, also in a page loaded again', async () => {
    const one = await openWindow('/w/other.txt')
    await one.start()
    fakeFile('/w/other.txt', 'x').failSaves('DISK_FULL', 507)
    typeAtEnd(await one.opened('/w/other.txt'), 'y')
    await wait(300)
    one.close()
    const two = await openWindow()
    await two.start()
    const again = await two.reload()
    await again.start()
    expect((await again.opened()).phase).toBe('ready')
  })
})
