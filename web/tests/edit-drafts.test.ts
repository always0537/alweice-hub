// Unsaved words kept in this browser (PRD-40): when they are written and forgotten, and that
// editing goes on where they cannot be.
import { ChangeSet, Text } from '@codemirror/state'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import { resetKeepalive } from '../src/files/edit/api'
import type { EditDoc } from '../src/files/edit/edits'
import { edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import {
  arrive,
  closeWindows,
  databases,
  fakeBrowser,
  kept,
  openWindow,
  PATH,
  type Row,
  wait,
  type Win,
} from './edit-windows-helpers'
import { answer, state, useFakeCore } from './harness'

useFakeCore()

const MIB = 1024 * 1024
let win: Win
let file: FakeFile
let doc: EditDoc

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
})
afterEach(() => {
  closeWindows()
  vi.restoreAllMocks()
})

async function opened(text = 'ab', over: Partial<FakeFile> = {}) {
  file = fakeFile(PATH, text, over)
  win = await openWindow(PATH)
  await win.start()
  doc = await win.opened()
}
/** The only record there is. */
async function only(): Promise<[string, Row]> {
  const all = [...(await kept())]
  expect(all).toHaveLength(1)
  return all[0]!
}
const none = async () => expect([...(await kept()).keys()]).toEqual([])
/** What the record says is shown. */
const wordsOf = (row: Row, base = row.base!) =>
  ChangeSet.fromJSON(row.changes).apply(Text.of(base.split('\n'))).toString()

describe('writing', () => {
  it('300 ms after the last key, and not while the user is typing', async () => {
    await opened('ab', { encoding: 'big5', eol: 'crlf' })
    for (const c of 'cdefg') {
      typeAtEnd(doc, c)
      await wait(299)
      await none()
    }
    await wait(1)
    const [key, row] = await only()
    expect(key).toMatch(/^\S+ local \/w\/a\.txt$/)
    expect(row).toEqual({
      base: 'ab',
      baseHash: file.hash,
      encoding: 'big5',
      picked: false,
      bom: false,
      eol: 'crlf',
      changes: ChangeSet.of({ from: 2, insert: 'cdefg' }, 2).toJSON(),
      sent: null,
      at: Date.now(),
    })
  })

  it('a base of up to 1 MB with the first words', async () => {
    await opened('x'.repeat(MIB))
    typeAtEnd(doc, 'y')
    await wait(300)
    expect((await only())[1].base).toHaveLength(MIB)
  })

  it('a longer one only when not saved for 3 seconds', async () => {
    await opened('x'.repeat(MIB + 1))
    const put = vi.spyOn(IDBObjectStore.prototype, 'put')
    typeAtEnd(doc, 'y')
    await wait(300)
    expect((await only())[1].base).toBeNull()
    await wait(700)
    expect(doc.status).toBe('saved')
    await wait(5000)
    await none()
    expect(put.mock.calls.filter(([row]) => (row as Row).base !== null)).toEqual([])

    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'z')
    await wait(2999)
    expect((await only())[1].base).toBeNull()
    await wait(1)
    expect((await only())[1].base).toHaveLength(MIB + 2)
  })

  it('what is sent at once; saved, only what is left', async () => {
    await opened()
    const { hash } = file
    typeAtEnd(doc, 'c')
    const release = file.holdSaves()
    await wait(1000)
    typeAtEnd(doc, 'd')
    const [, before] = await only()
    expect(before).toMatchObject({ base: 'ab', baseHash: hash })
    expect(before.sent).toEqual(ChangeSet.of({ from: 2, insert: 'c' }, 2).toJSON())

    release()
    await arrive()
    const [, after] = await only()
    expect(after).toMatchObject({ base: 'abc', baseHash: file.hash, sent: null })
    expect(wordsOf(after)).toBe('abcd')
    await wait(1000)
    expect(file.text).toBe('abcd')
    await none()
    await wait(5000)
    await none()
  })

  it('the write goes out before the save does', async () => {
    await opened()
    typeAtEnd(doc, 'c')
    await wait(300)
    const put = vi.spyOn(IDBObjectStore.prototype, 'put')
    let keptBefore = 0
    const plain = globalThis.fetch
    vi.stubGlobal('fetch', (...args: Parameters<typeof fetch>) => {
      if (args[1]?.method === 'PUT') keptBefore = put.mock.calls.length
      return plain(...args)
    })
    void doc.flush()
    expect(keptBefore).toBe(1)
    expect((put.mock.calls[0]![0] as Row).sent).not.toBeNull()
  })

  for (const [name, leave] of [
    ['pagehide', () => window.dispatchEvent(new Event('pagehide'))],
    [
      'hidden',
      () => {
        vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
        document.dispatchEvent(new Event('visibilitychange'))
      },
    ],
  ] as const) {
    it(`leaving the page (${name}), at once`, async () => {
      await opened()
      typeAtEnd(doc, 'c')
      // Else leaving saves the file too, which writes at once by itself.
      file.remove()
      await win.heard()
      await none()
      leave()
      await arrive()
      vi.restoreAllMocks()
      expect(wordsOf((await only())[1])).toBe('abc')
    })
  }
})

describe('forgetting', () => {
  it('discarded, or theirs taken', async () => {
    await opened()
    typeAtEnd(doc, 'c')
    await wait(300)
    await only()
    doc.discard()
    await arrive()
    await none()

    typeAtEnd(doc, 'c')
    file.set('theirs')
    await win.heard()
    await wait(300)
    await only()
    await doc.useTheirs()
    await arrive()
    await none()
  })

  it('the tab closed, also right after a key', async () => {
    await opened()
    typeAtEnd(doc, 'c')
    await wait(300)
    typeAtEnd(doc, 'd')
    win.setTabs([])
    await wait(5000)
    await none()
  })

  it('not on locking', async () => {
    await opened()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    win.lockState.locked = true
    await wait(300)
    expect(wordsOf((await only())[1])).toBe('abc')
    win.lockState.locked = false
    await arrive()
    await only()
  })

  for (const loading of [false, true]) {
    const name = loading ? 'loaded without being signed in' : 'signing out'
    it(`${name}: the whole database, also with another window open`, async () => {
      await opened()
      file.failSaves('DISK_FULL', 507)
      typeAtEnd(doc, 'c')
      await wait(300)
      await only()
      const other = await openWindow()
      if (loading) other.session.phase = 'loading'
      else await other.start()
      const scope = effectScope()
      scope.run(() => other.watchSignIn())
      other.session.signedIn = false
      await arrive()
      other.session.phase = 'ready'
      await arrive()
      expect(await databases()).toEqual([])
      scope.stop()

      // The one still open makes it again when it needs it.
      typeAtEnd(doc, 'd')
      await wait(300)
      expect(wordsOf((await only())[1])).toBe('abcd')
    })
  }

  it('signing out with words unsaved leaves nothing that makes it again', async () => {
    await opened()
    const scope = effectScope()
    scope.run(() => win.watchSignIn())
    typeAtEnd(doc, 'c')
    await wait(300)
    typeAtEnd(doc, 'd')
    win.session.signedIn = false
    await wait(5000)
    expect(await databases()).toEqual([])
    scope.stop()
  })
})

describe('renamed in the Hub', () => {
  for (const [name, from, to] of [
    ['the file', PATH, '/w/b.txt'],
    ['a folder above it', '/w', '/v'],
  ] as const) {
    it(`${name}: the record goes along`, async () => {
      await opened()
      file.failSaves('DISK_FULL', 507)
      typeAtEnd(doc, 'c')
      await wait(1000)
      const [key, row] = await only()
      const path = name === 'the file' ? to : '/v/a.txt'
      file.move(path)
      win.retargetEdits('local', from, to)
      win.setTabs([path])
      await arrive()
      const [moved, now] = await only()
      expect(moved).toBe(key.replace(PATH, path))
      expect(now).toEqual(row)
      typeAtEnd(doc, 'd')
      await wait(300)
      expect((await only())[0]).toBe(moved)
    })
  }
})

describe('a browser that cannot keep them', () => {
  const cannotOpen = () =>
    vi.stubGlobal('indexedDB', {
      open() {
        const req = { onerror: null as (() => void) | null }
        void Promise.resolve().then(() => req.onerror?.())
        return req
      },
      deleteDatabase() {},
    })
  const full = () => {
    vi.spyOn(IDBObjectStore.prototype, 'put').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError')
    })
  }
  const fullLater = () => {
    vi.spyOn(IDBObjectStore.prototype, 'put').mockImplementation(function (this: IDBObjectStore) {
      this.transaction.abort()
      return {} as IDBRequest<IDBValidKey>
    })
  }
  for (const [name, breakIt] of [
    ['no IndexedDB', () => vi.stubGlobal('indexedDB', undefined)],
    ['it cannot be opened', cannotOpen],
    [
      'opening it throws',
      () => {
        vi.stubGlobal('indexedDB', {
          open() {
            throw new DOMException('no', 'SecurityError')
          },
        })
      },
    ],
    ['it is full', full],
    ['it is full, found out later', fullLater],
  ] as const) {
    it(`${name}: typing and saving go on, and it is said when words are stuck`, async () => {
      const good = indexedDB
      breakIt()
      await opened()
      typeAtEnd(doc, 'c')
      await wait(300)
      expect(doc.notice).toBeNull()
      await wait(700)
      expect(file.text).toBe('abc')
      expect(doc).toMatchObject({ status: 'saved', notice: null })

      file.failSaves('DISK_FULL', 507)
      typeAtEnd(doc, 'd')
      await wait(1000)
      const next = { kind: 'failed', detail: 'DISK_FULL' }
      expect(doc.notice).toEqual({ kind: 'cannot-keep', next })

      vi.restoreAllMocks()
      vi.stubGlobal('indexedDB', good)
      const end = doc.state!.doc.length
      edit(doc, end, end, 'e')
      await wait(300)
      expect(doc.notice).toEqual(next)
      expect(wordsOf((await only())[1])).toBe('abcde')
    })
  }
})
