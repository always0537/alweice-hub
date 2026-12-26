// Editing while the file's machine or the Hub cannot be reached (PRD-40): typing goes on, what is
// unsaved waits, and it is compared with the disk before it is saved.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { API_VERSION, type MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { arrive, edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { box } from './file-tab-helpers'
import { answer, calls, state, useFakeCore } from './harness'

useFakeCore()

const PATH = '/w/a.txt'
const AUTH = 'GET /api/auth/state'

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  session.signedIn = true
  resetKeepalive()
  answer(AUTH, state(true, true))
})
afterEach(() => {
  vi.useRealTimers()
})

function machine(over: Partial<MachineView> = {}) {
  machinesState.list = [box({ features: ['files', 'files-edit'], ...over })]
  machinesState.order = ['local', 'm1']
  machinesState.loaded = true
}
async function opened(m: string, path = PATH): Promise<[FakeFile, EditDoc]> {
  const file = fakeFile(path, 'ab', {}, m)
  const doc = openEdit(m, path)
  await arrive()
  return [file, doc]
}
const wait = async (ms: number) => {
  await vi.advanceTimersByTimeAsync(ms)
  await arrive()
}
const polls = () => calls.filter((c) => `${c.method} ${c.path}` === AUTH).length
/** The polls and everything asked of a file; the watch renews itself on its own time. */
const asked = () => polls() + calls.filter((c) => c.path.includes('/files/edit')).length
const SAVED = { status: 'saved', notice: null, stuck: false }
const waiting = (kind: string) => ({ status: 'not-saved', stuck: true, notice: { kind } })

describe('another machine that is offline', () => {
  beforeEach(() => machine())

  it('found out by the save: it is saved once the machine is back', async () => {
    const [file, doc] = await opened('m1')
    file.failSaves('MACHINE_OFFLINE', 503)
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect(doc).toMatchObject(waiting('offline'))
    machine({ state: 'offline' })
    await arrive()
    file.failSaves(null)
    typeAtEnd(doc, 'd')
    await wait(60_000)
    expect(await doc.flush()).toBe(false)
    expect(file.saves).toHaveLength(1)
    expect(polls()).toBe(0)
    const reads = file.reads.length
    machine()
    await arrive()
    expect(file.reads.length).toBeGreaterThan(reads)
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject(SAVED)
  })

  it('known from its state: said as soon as there is something unsaved', async () => {
    const [one, doc] = await opened('m1')
    const [two, other] = await opened('m1', '/w/b.txt')
    typeAtEnd(doc, 'c')
    machine({ state: 'connecting' })
    await arrive()
    expect(doc).toMatchObject(waiting('offline'))
    expect(other).toMatchObject({ status: null, notice: null, stuck: false })
    typeAtEnd(other, 'd')
    expect(other).toMatchObject(waiting('offline'))
    await wait(5000)
    expect(one.saves).toHaveLength(0)
    machine()
    await arrive()
    expect([one.text, two.text]).toEqual(['abc', 'abd'])
  })

  it('changed meanwhile, it is not written over', async () => {
    const [file, doc] = await opened('m1')
    machine({ state: 'offline' })
    await arrive()
    typeAtEnd(doc, 'c')
    file.set('theirs')
    machine()
    await arrive()
    expect(file.saves).toHaveLength(0)
    expect(doc).toMatchObject({ ...waiting('changed'), theirsHash: file.hash })
  })

  it('no answer through a Hub that answers: tried again every 5 seconds', async () => {
    const [file, doc] = await opened('m1')
    file.loseSaves('unwritten')
    file.loseReads(true)
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect(doc).toMatchObject(waiting('offline'))
    const reads = file.reads.length
    await wait(5000)
    await wait(5000)
    expect(file.reads).toHaveLength(reads + 2)
    expect(doc).toMatchObject(waiting('offline'))
    file.loseSaves(null)
    file.loseReads(false)
    await wait(5000)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject(SAVED)
    const count = asked()
    await wait(20_000)
    expect(asked()).toBe(count)
  })

  it('no answer from either: it is the Hub', async () => {
    const [file, doc] = await opened('m1')
    file.loseSaves('unwritten')
    answer(AUTH, 'network-error')
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect(doc).toMatchObject(waiting('no-hub'))
    expect(session.phase).toBe('ready')
  })

  it('another version of the Hub there', async () => {
    const [file, doc] = await opened('m1')
    file.failSaves('MACHINE_INCOMPATIBLE', 409)
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect(doc).toMatchObject(waiting('incompatible'))
    machine({ compatible: false })
    await arrive()
    expect(doc).toMatchObject(waiting('incompatible'))
    file.failSaves(null)
    machine()
    await arrive()
    expect(doc).toMatchObject(SAVED)
  })
})

describe('the Hub back while a machine is still away', () => {
  it('a file there with nothing unsaved is still known to be offline', async () => {
    machine({ state: 'offline' })
    fakeFile(PATH, 'ab', {}, 'm1')
    machine()
    const doc = openEdit('m1', PATH)
    await arrive()
    machine({ state: 'offline' })
    await arrive()
    session.phase = 'unreachable'
    await arrive()
    session.phase = 'ready'
    await arrive()
    typeAtEnd(doc, 'c')
    expect(doc).toMatchObject(waiting('offline'))
  })
})

describe('a Hub that cannot edit any more, found out while a file is read', () => {
  for (const [name, choose] of [
    ['useTheirs', (doc: EditDoc) => doc.useTheirs()],
    ['keepMine', (doc: EditDoc) => doc.keepMine(doc.theirsHash!)],
    ['reopenWith', (doc: EditDoc) => doc.reopenWith('big5')],
  ] as const) {
    for (const fails of [false, true]) {
      it(`${name}, the read ${fails ? 'failing' : 'answered'}: no text shows`, async () => {
        machine()
        const [file, doc] = await opened('m1')
        if (name !== 'reopenWith') {
          typeAtEnd(doc, 'c')
          file.set('theirs')
          await wait(1000)
        }
        if (fails) file.failReads('FILE_UNREADABLE')
        const release = file.holdReads()
        const done = choose(doc)
        await arrive()
        doc.discard()
        machine({ features: ['files'] })
        await arrive()
        release()
        await done
        await arrive()
        expect(doc).toMatchObject({ phase: 'ready', readonly: 'outdated', state: null })
        expect(doc).toMatchObject({ notice: null, stuck: false })
      })
    }
  }
})

describe('a choice made while the Hub cannot be reached', () => {
  it('is not carried out later: what it was about did not show', async () => {
    const [file, doc] = await opened('local')
    const release = file.holdSaves()
    typeAtEnd(doc, 'c')
    file.remove()
    await wait(1000)
    file.failSaves('ITEM_GONE', 404)
    session.phase = 'unreachable'
    await arrive()
    const chosen = [doc.saveAgain(), doc.convertToUtf8()]
    session.phase = 'ready'
    release()
    await Promise.all(chosen)
    await wait(1000)
    expect(file.there).toBe(false)
    expect(file.saves).toHaveLength(1)
    expect(doc.notice).toEqual({ kind: 'deleted' })
  })
})

describe('keeping mine without an answer', () => {
  it('written late, it is not taken for a change by others', async () => {
    const [file, doc] = await opened('local')
    typeAtEnd(doc, 'c')
    file.set('theirs')
    await wait(1000)
    file.loseSaves('unwritten')
    expect(await doc.keepMine(doc.theirsHash!)).toBe('failed')
    expect(doc.notice?.kind).toBe('no-hub')
    file.loseSaves(null)
    await wait(5000)
    expect(doc.notice).toEqual({ kind: 'changed' })
    typeAtEnd(doc, 'd')
    file.set('abc')
    await wait(30_000)
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject(SAVED)
  })
})

describe('an earlier save written late', () => {
  /** `c` was sent and not answered; the disk had it only after the file was compared. */
  async function late() {
    const [file, doc] = await opened('local')
    file.loseSaves('unwritten')
    typeAtEnd(doc, 'c')
    await wait(1000)
    typeAtEnd(doc, 'd')
    file.loseSaves(null)
    await wait(4999)
    const release = file.holdSaves()
    await wait(1)
    typeAtEnd(doc, 'e')
    file.set('abc')
    return { file, doc, release }
  }

  it('flush is done only once the rest is on the disk too', async () => {
    const { file, doc, release } = await late()
    const flushed = doc.flush()
    release()
    expect(await flushed).toBe(true)
    expect(file.text).toBe('abcde')
  })

  it('and says so when the rest fails', async () => {
    const { file, doc, release } = await late()
    const flushed = doc.flush()
    const releaseReads = file.holdReads()
    release()
    await arrive()
    file.failSaves('DISK_FULL', 507)
    releaseReads()
    expect(await flushed).toBe(false)
    expect(file.text).toBe('abc')
    expect(doc.notice).toEqual({ kind: 'failed', detail: 'DISK_FULL' })
  })
})

describe('a save without an answer, undone meanwhile', () => {
  it('discarded, but written: the file goes back to what it was', async () => {
    const [file, doc] = await opened('local')
    file.loseSaves('written')
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect(file.text).toBe('abc')
    file.loseSaves(null)
    doc.discard()
    expect(doc.text()).toBe('ab')
    await wait(10_000)
    expect(doc.text()).toBe('ab')
    expect(file.text).toBe('ab')
    expect(doc).toMatchObject(SAVED)
  })

  it('discarded after the disk was found without it: that is the end of it', async () => {
    const [file, doc] = await opened('local')
    file.loseSaves('unwritten')
    typeAtEnd(doc, 'c')
    await wait(1000)
    file.loseSaves(null)
    await wait(4600)
    typeAtEnd(doc, 'd')
    await wait(500)
    doc.discard()
    await wait(10_000)
    expect(file.text).toBe('ab')
    expect(doc.text()).toBe('ab')
    expect(doc).toMatchObject(SAVED)
  })

  it('typed over and put back, there is nothing to decide either', async () => {
    const [file, doc] = await opened('local')
    file.loseSaves('unwritten')
    edit(doc, 0, 1, 'X')
    await wait(1000)
    edit(doc, 0, 1, 'a')
    file.loseSaves(null)
    file.set('theirs')
    await wait(10_000)
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject(SAVED)
  })

  for (const [name, change, expected] of [
    ['changed by others', (f: FakeFile) => f.set('theirs'), { phase: 'ready', text: 'theirs' }],
    ['deleted', (f: FakeFile) => f.remove(), { phase: 'ready', text: 'ab' }],
    ['binary by now', (f: FakeFile) => f.set('\0'), { phase: 'not-text', text: '' }],
  ] as const) {
    it(`${name}: there is nothing to decide, what is there shows`, async () => {
      const [file, doc] = await opened('local')
      file.loseSaves('unwritten')
      typeAtEnd(doc, 'c')
      await wait(1000)
      const end = doc.state!.doc.length
      edit(doc, end - 1, end, '')
      file.loseSaves(null)
      change(file)
      await wait(60_000)
      expect({ phase: doc.phase, text: doc.text() }).toEqual(expected)
      expect(doc).toMatchObject({ notice: null, stuck: false })
      expect(file.saves).toHaveLength(1)
    })
  }
})

describe('the Hub that cannot be reached', () => {
  it('found out by the save: asked every 5 seconds, once for all files', async () => {
    const [one, doc] = await opened('local')
    const [two, other] = await opened('local', '/w/b.txt')
    for (const f of [one, two]) f.loseSaves('unwritten')
    answer(AUTH, 'network-error')
    typeAtEnd(doc, 'c')
    typeAtEnd(other, 'c')
    await wait(1000)
    expect(doc).toMatchObject(waiting('no-hub'))
    expect(other).toMatchObject(waiting('no-hub'))
    expect(session.phase).toBe('ready')
    expect(await doc.flush()).toBe(false)
    await wait(4999)
    expect(polls()).toBe(0)
    await wait(1)
    expect(polls()).toBe(1)
    await wait(5000)
    expect(polls()).toBe(2)
    typeAtEnd(doc, 'd')
    for (const f of [one, two]) f.loseSaves(null)
    answer(AUTH, state(true, true))
    await wait(5000)
    expect([one.text, two.text]).toEqual(['abcd', 'abc'])
    expect(doc).toMatchObject(SAVED)
    const count = asked()
    await wait(20_000)
    expect(asked()).toBe(count)
  })

  it('locked there: nothing is sent until it is not', async () => {
    const [file, doc] = await opened('local')
    file.loseSaves('unwritten')
    typeAtEnd(doc, 'c')
    answer(AUTH, state(true, true, API_VERSION, { locked: true }))
    await wait(1000)
    file.loseSaves(null)
    await wait(20_000)
    expect(file.saves).toHaveLength(1)
    answer(AUTH, state(true, true))
    await wait(5000)
    expect(file.text).toBe('abc')
  })

  it('found out by anything else: every open file says so', async () => {
    const [, doc] = await opened('local')
    const [file, typedIn] = await opened('local', '/w/b.txt')
    typeAtEnd(typedIn, 'c')
    answer(AUTH, 'network-error')
    session.phase = 'unreachable'
    await arrive()
    expect(doc).toMatchObject({ status: null, notice: { kind: 'no-hub' }, stuck: false })
    expect(typedIn).toMatchObject(waiting('no-hub'))
    await wait(5000)
    expect(polls()).toBe(1)
    expect(file.saves).toHaveLength(0)
    answer(AUTH, state(true, true))
    await wait(5000)
    expect(file.text).toBe('abc')
    session.phase = 'ready'
    await arrive()
    expect(doc.notice).toBeNull()
    expect(typedIn).toMatchObject(SAVED)
    const count = polls()
    await wait(20_000)
    expect(polls()).toBe(count)
  })
})
