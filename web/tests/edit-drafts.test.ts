// Unsaved words kept in this browser (PRD-40): when they are written and forgotten, and that
// editing goes on where they cannot be.
import { ChangeSet, Text } from '@codemirror/state'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import type { MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import type { EditDoc } from '../src/files/edit/edits'
import { edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import {
  arrive,
  closeWindows,
  databases,
  fakeBrowser,
  keep,
  kept,
  openWindow,
  PATH,
  type Row,
  wait,
  type Win,
} from './edit-windows-helpers'
import { box } from './file-tab-helpers'
import { answer, calls, state, useFakeCore } from './harness'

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

  it('without waiting for an answer, as the page may be loaded again right away', async () => {
    await opened()
    typeAtEnd(doc, 'c')
    file.failSaves('DISK_FULL')
    await wait(1000)
    await only()
    const { delete: remove } = IDBObjectStore.prototype
    const ended: ReturnType<typeof vi.spyOn>[] = []
    vi.spyOn(IDBObjectStore.prototype, 'delete').mockImplementation(function (
      this: IDBObjectStore,
      key,
    ) {
      ended.push(vi.spyOn(this.transaction, 'commit'))
      return remove.call(this, key)
    })
    doc.discard()
    await arrive()
    expect(ended).toHaveLength(1)
    expect(ended[0]).toHaveBeenCalledTimes(1)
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

describe('loaded again', () => {
  const box1 = (over: Partial<MachineView> = {}) =>
    box({ features: ['files', 'files-edit'], ...over })
  const SAVED = { status: 'saved', notice: null, stuck: false }

  /** `c` was typed into `ab` and could not be saved; then the page goes. */
  async function left(over: Partial<FakeFile> = {}, m = 'local') {
    file = fakeFile(PATH, 'ab', over, m)
    win = await openWindow(`${m} ${PATH}`)
    if (m !== 'local') win.machine([box1()])
    await win.start()
    doc = await win.opened(PATH, m)
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await wait(1000)
    file.failSaves(null)
    await only()
  }

  it('the words are there before the disk was read, then they are saved', async () => {
    await left()
    win = await win.reload(PATH)
    const release = file.holdReads()
    await win.start()
    doc = win.editOf('local', PATH)!
    expect(doc.text()).toBe('abc')
    expect(doc.phase).toBe('ready')
    expect(file.text).toBe('ab')
    release()
    await arrive()
    await wait(1000)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject(SAVED)
    await none()
  })

  it('changed by others, deleted: said so, and kept', async () => {
    await left()
    file.set('theirs')
    win = await win.reload(PATH)
    await win.start()
    doc = win.editOf('local', PATH)!
    expect(doc).toMatchObject({ notice: { kind: 'changed' }, status: 'not-saved' })
    expect(doc.text()).toBe('abc')

    file.remove()
    win = await win.reload(PATH)
    await win.start()
    doc = win.editOf('local', PATH)!
    expect(doc.notice).toEqual({ kind: 'deleted' })
    expect(doc.text()).toBe('abc')
    await wait(5000)
    expect(wordsOf((await only())[1])).toBe('abc')
  })

  it('deleted while a discard was being saved, then typed in: the words are kept', async () => {
    await opened()
    typeAtEnd(doc, 'c')
    const release = file.holdSaves()
    await wait(1000)
    doc.discard()
    release()
    // That one is written; the save that takes it out again finds the file gone.
    const releaseNext = file.holdSaves()
    await arrive()
    expect(file.text).toBe('abc')
    file.remove()
    releaseNext()
    await arrive()
    typeAtEnd(doc, 'new')
    await wait(1000)
    const [, row] = await only()
    expect(row.baseHash).toBe('')
    win = await win.reload(PATH)
    await win.start()
    doc = win.editOf('local', PATH)!
    expect(doc.notice).toEqual({ kind: 'deleted' })
    expect(doc.text()).toBe('abnew')
    expect(wordsOf((await only())[1])).toBe('abnew')
  })

  it('its machine offline: the words show', async () => {
    await left({}, 'm1')
    win = await win.reload(`m1 ${PATH}`)
    win.machine([box1({ state: 'offline' })])
    await win.start()
    doc = win.editOf('m1', PATH)!
    expect(doc.notice).toEqual({ kind: 'offline' })
    expect(doc.text()).toBe('abc')
  })

  it('what was sent and got there after all counts as saved', async () => {
    await opened()
    file.loseSaves('written')
    typeAtEnd(doc, 'c')
    const release = file.holdSaves()
    await wait(1000)
    typeAtEnd(doc, 'd')
    await wait(300)
    win.close()
    release()
    await arrive()
    expect(file.text).toBe('abc')
    file.loseSaves(null)
    win = await win.duplicate(PATH)
    await win.start()
    doc = win.editOf('local', PATH)!
    expect(doc.notice).toBeNull()
    await wait(1000)
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject(SAVED)
    await none()
  })

  describe('a long file whose base was not kept', () => {
    const LONG = 'x'.repeat(MIB + 1)
    async function leftLong() {
      await opened(LONG)
      file.failSaves('DISK_FULL', 507)
      typeAtEnd(doc, 'c')
      await wait(300)
      expect((await only())[1].base).toBeNull()
      win = await win.reload(PATH)
    }

    it('the disk still having it, the words are there', async () => {
      await leftLong()
      await win.start()
      doc = win.editOf('local', PATH)!
      expect(doc.text() === `${LONG}c`).toBe(true)
      // Still not saved: now the base is kept too.
      await wait(3000)
      expect((await only())[1].base).toHaveLength(MIB + 1)
      win = await win.reload(PATH)
      file.failSaves(null)
      await win.start()
      await wait(1000)
      expect(file.text === `${LONG}c`).toBe(true)
      await none()
    })

    it('the disk having other content, that shows', async () => {
      await leftLong()
      file.set('other')
      await win.start()
      doc = win.editOf('local', PATH)!
      expect(doc.text()).toBe('other')
      expect(doc).toMatchObject({ phase: 'ready', notice: null, stuck: false })
      await none()
    })
  })

  it('a base already kept stays kept while it is waited for', async () => {
    const LONG = 'x'.repeat(MIB + 1)
    await opened(LONG)
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await wait(3000)
    win = await win.reload(PATH)
    await win.start()
    typeAtEnd(win.editOf('local', PATH)!, 'd')
    await wait(300)
    expect((await only())[1].base).toHaveLength(MIB + 1)
  })

  it('an encoding that was picked is used again; a guessed one is not asked for', async () => {
    await opened('ab', { encoding: 'big5' })
    await doc.reopenWith('gb18030')
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await wait(1000)
    file.failSaves(null)
    file.reads.length = 0
    win = await win.reload(PATH)
    await win.start()
    await wait(1000)
    expect(file.reads[0]).toMatchObject({ encoding: 'gb18030' })
    expect(file.saves.at(-1)).toMatchObject({ encoding: 'gb18030' })
    expect(file.text).toBe('abc')
    win.close()

    await left({ encoding: 'big5' })
    file.reads.length = 0
    win = await win.reload(PATH)
    await win.start()
    expect(file.reads[0]).not.toHaveProperty('encoding')
    await wait(1000)
    expect(file.saves.at(-1)).toMatchObject({ encoding: 'big5' })
  })

  it('a file without a tab: its words are deleted', async () => {
    await left()
    win = await win.reload()
    await win.start()
    expect(win.editOf('local', PATH)).toBeNull()
    await none()
  })

  it('unlocked: what is open stays as it is', async () => {
    await opened()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await wait(1000)
    typeAtEnd(doc, 'd')
    const { state: before, rev } = doc
    win.lockState.locked = true
    await arrive()
    win.lockState.locked = false
    await win.start()
    expect(win.editOf('local', PATH)).toBe(doc)
    expect(doc.state).toBe(before)
    expect(doc.rev).toBe(rev)
    await wait(300)
    expect(wordsOf((await only())[1])).toBe('abcd')
  })

  it('a file opened before the records were read waits for its own', async () => {
    await left()
    win = await win.reload(PATH)
    const started = win.startEdits()
    file.reads.length = 0
    doc = win.openEdit('local', PATH)
    expect(doc.phase).toBe('loading')
    expect(file.reads).toHaveLength(0)
    const release = file.holdReads()
    await arrive()
    await wait(1000)
    await started
    expect(doc).toMatchObject({ phase: 'ready', rev: 0 })
    expect(doc.text()).toBe('abc')
    release()
    await arrive()
    await wait(1000)
    expect(file.text).toBe('abc')
    await none()
  })

  it('closed while it waits for them, they are deleted', async () => {
    await left()
    win = await win.reload(PATH)
    void win.startEdits()
    win.openEdit('local', PATH)
    await vi.advanceTimersByTimeAsync(0)
    win.setTabs([])
    await wait(1000)
    expect(win.editOf('local', PATH)).toBeNull()
    await none()
  })

  it('a Hub that cannot edit: they wait until it can', async () => {
    await left({}, 'm1')
    win = await win.reload(`m1 ${PATH}`)
    win.machine([box1({ features: ['files'] })])
    await win.start()
    doc = win.editOf('m1', PATH)!
    expect(doc).toMatchObject({ readonly: 'outdated', state: null })
    await only()
    win.machine([box1()])
    await arrive()
    await wait(1000)
    expect(file.text).toBe('abc')
    await none()
  })

  it('a Hub that cannot edit, the file opened first: they go with its tab', async () => {
    await left({}, 'm1')
    win = await win.reload(`m1 ${PATH}`)
    win.machine([box1({ features: ['files'] })])
    const started = win.startEdits()
    win.openEdit('m1', PATH)
    await wait(200)
    await started
    await only()
    win.setTabs([])
    await arrive()
    await none()
  })

  it('a Hub found out to be one that cannot edit while they are asked for', async () => {
    await left({}, 'm1')
    win = await win.reload(`m1 ${PATH}`)
    void win.startEdits()
    doc = win.openEdit('m1', PATH)
    await wait(50)
    const outdated = { phase: 'ready', readonly: 'outdated', state: null, status: null }
    // It says so, then can, then cannot again: they are asked for once.
    for (const features of [['files'], ['files', 'files-edit'], ['files']]) {
      win.machine([box1({ features })])
      await arrive()
    }
    await wait(200)
    expect(doc).toMatchObject(outdated)
    expect(wordsOf((await only())[1])).toBe('abc')
    win.machine([box1()])
    await arrive()
    expect(doc.text()).toBe('abc')
    await wait(1000)
    expect(file.text).toBe('abc')
    await none()
  })

  it('a browser that cannot read them: files open as they are', async () => {
    await left()
    win = await win.reload(PATH)
    vi.stubGlobal('indexedDB', undefined)
    await win.start()
    doc = await win.opened()
    expect(doc.text()).toBe('ab')
  })
})

describe('a machine that was removed', () => {
  const row = (): Row => ({
    base: 'ab',
    baseHash: 'h',
    encoding: 'utf-8',
    picked: false,
    bom: false,
    eol: 'lf',
    changes: ChangeSet.of({ from: 2, insert: 'c' }, 2).toJSON(),
    sent: null,
    at: 1,
  })
  it('its words go, whichever window kept them, once the list was read', async () => {
    await keep(['other', 'm1', PATH], row())
    await keep(['other', 'm2', PATH], row())
    await keep(['other', 'local', PATH], row())
    win = await openWindow()
    await win.start()
    expect(await kept()).toHaveProperty('size', 3)
    win.machine([box({ id: 'm1' }), box({ id: 'm2' })])
    await arrive()
    expect(await kept()).toHaveProperty('size', 3)
    win.machine([box({ id: 'm2' })])
    await arrive()
    expect([...(await kept()).keys()]).toEqual([`other local ${PATH}`, `other m2 ${PATH}`])
    // Locking empties the list.
    win.machinesState.loaded = false
    win.machinesState.order = ['local']
    await arrive()
    expect(await kept()).toHaveProperty('size', 2)
    expect(calls.filter((c) => c.path.includes('/files/edit'))).toEqual([])
  })
})

describe('a database that does not open', () => {
  /** Attempts to open it are answered only from when the function returned is called. */
  function hold(): () => void {
    const real = indexedDB
    const held: (() => void)[] = []
    let on = true
    vi.stubGlobal('indexedDB', {
      open(name: string, version: number) {
        if (!on) return real.open(name, version)
        const req: Partial<Record<keyof IDBOpenDBRequest, unknown>> = {}
        held.push(() => {
          const r = real.open(name, version)
          r.onupgradeneeded = () => {
            req.result = r.result
            ;(req.onupgradeneeded as () => void)()
          }
          r.onsuccess = () => {
            req.result = r.result
            ;(req.onsuccess as () => void)()
          }
        })
        return req
      },
      deleteDatabase: (name: string) => real.deleteDatabase(name),
      databases: () => real.databases(),
    })
    return () => {
      on = false
      for (const go of held) go()
    }
  }

  it('files open after 3 seconds, and are saved; it is used once it opens', async () => {
    const release = hold()
    file = fakeFile(PATH, 'ab')
    win = await openWindow(PATH)
    void win.startEdits()
    doc = await win.opened()
    await wait(2999)
    expect(doc.phase).toBe('loading')
    await wait(1)
    expect(doc.phase).toBe('ready')
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject({ status: 'saved', notice: null })

    // The next one does not wait as long again.
    const other = '/w/b.txt'
    fakeFile(other, 'x')
    expect((await win.opened(other)).phase).toBe('ready')

    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'd')
    await wait(4000)
    const next = { kind: 'failed', detail: 'DISK_FULL' }
    expect(doc.notice).toEqual({ kind: 'cannot-keep', next })
    release()
    await arrive()
    expect(doc.notice).toEqual(next)
    expect(wordsOf((await only())[1])).toBe('abcd')

    // None of the attempts holds up signing out.
    win.close()
    win.clearEditDrafts()
    await arrive()
    expect(await databases()).toEqual([])
  })

  it('signed out before it opened: what comes late is closed', async () => {
    const release = hold()
    win = await openWindow()
    void win.startEdits()
    await wait(4000)
    win.clearEditDrafts()
    release()
    await arrive()
    indexedDB.deleteDatabase('alweice-edits')
    await arrive()
    expect(await databases()).toEqual([])
  })

  it('words kept before are not written over: they are there the next time', async () => {
    await opened()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'old')
    await wait(1000)
    win = await win.reload(PATH)
    const release = hold()
    void win.startEdits()
    doc = await win.opened()
    await wait(200)
    await wait(3000)
    expect(doc.text()).toBe('ab')
    typeAtEnd(doc, 'new')
    await wait(1000)
    release()
    await arrive()
    const words = [...(await kept()).values()].map((row) => wordsOf(row))
    expect(words.sort()).toEqual(['abnew', 'abold'])
  })
})
