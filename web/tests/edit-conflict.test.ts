// What stops a file from being saved by itself (PRD-40): others changed it, it was deleted, its
// encoding cannot hold a character, it cannot be written; and what the user can do about each.
import { undoDepth } from '@codemirror/commands'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetKeepalive, type SaveBody } from '../src/files/edit/api'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { session } from '../src/session'
import { arrive, edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { filesChanged, openEvents } from './file-tab-helpers'
import { answer, state, useFakeCore } from './harness'

useFakeCore()

const PATH = '/w/a.txt'
const MIB = 1024 * 1024
let file: FakeFile
let doc: EditDoc

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
  openEvents()
})
afterEach(() => {
  vi.useRealTimers()
})

async function opened(text = 'one\ntwo\nthree\n', over: Partial<FakeFile> = {}) {
  file = fakeFile(PATH, text, over)
  doc = openEdit('local', PATH)
  await arrive()
}
async function heard() {
  filesChanged(PATH)
  await arrive()
}
async function pause() {
  await vi.advanceTimersByTimeAsync(1000)
  await arrive()
}
const lastSave = () => file.saves.at(-1) as SaveBody
const SAVED = { status: 'saved', notice: null, stuck: false, theirsHash: null }
const stuckOn = (notice: object) => ({ status: 'not-saved', stuck: true, notice })

/** Something typed at the end, then others write `theirs`. */
async function conflict(theirs = 'one\n2\nthree\n') {
  await opened()
  typeAtEnd(doc, 'mine')
  file.set(theirs)
  await heard()
}

describe('changed by others while something is unsaved', () => {
  it('nothing is saved, and the notice follows the disk', async () => {
    await conflict()
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
    typeAtEnd(doc, '!')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(await doc.flush()).toBe(false)
    window.dispatchEvent(new Event('pagehide'))
    expect(file.saves).toHaveLength(0)

    file.set('again')
    await heard()
    expect(doc.theirsHash).toBe(file.hash)
    expect(doc.text()).toBe('one\ntwo\nthree\nmine!')
  })

  it('found out by the save, the same', async () => {
    await opened()
    typeAtEnd(doc, 'mine')
    file.set('theirs')
    await pause()
    expect(file.text).toBe('theirs')
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
  })

  it('goes away once the disk has the old content again, and saving goes on', async () => {
    await conflict()
    file.set('one\ntwo\nthree\n')
    await heard()
    await pause()
    expect(file.text).toBe('one\ntwo\nthree\nmine')
    expect(doc).toMatchObject(SAVED)
  })

  it('goes away once the disk has what is shown', async () => {
    await conflict()
    file.set('one\ntwo\nthree\nmine')
    await heard()
    expect(file.saves).toHaveLength(0)
    expect(doc).toMatchObject({ ...SAVED, rev: 0 })
  })

  it('taken back by the user, the new content shows', async () => {
    await conflict()
    const end = doc.state!.doc.length
    edit(doc, end - 4, end, '')
    await pause()
    expect(doc.text()).toBe(file.text)
    expect(doc).toMatchObject(SAVED)
  })

  it('grown past 10 MB by others, it is still a conflict', async () => {
    await conflict('x'.repeat(10 * MIB + 1))
    expect(file.reads.at(-1)).toMatchObject({ editing: '1' })
    expect(doc).toMatchObject({ phase: 'ready', ...stuckOn({ kind: 'changed' }) })
  })

  it('typed in while the read is on its way: read again as a file being edited', async () => {
    await opened()
    file.set('x'.repeat(10 * MIB + 1))
    const release = file.holdReads()
    await heard()
    typeAtEnd(doc, 'mine')
    release()
    await arrive()
    expect(doc).toMatchObject({ phase: 'ready', ...stuckOn({ kind: 'changed' }) })
    expect(doc.text()).toContain('mine')
  })
})

describe('keeping mine', () => {
  it('writes only what is between the two, and saving goes on', async () => {
    await conflict()
    expect(await doc.keepMine(doc.theirsHash!)).toBe('saved')
    expect(file.text).toBe('one\ntwo\nthree\nmine')
    expect(lastSave().changes).toEqual([{ from: 4, to: 12, insert: 'two\nthree\nmine' }])
    expect(doc).toMatchObject({ ...SAVED, rev: 0 })
    typeAtEnd(doc, '!')
    await pause()
    expect(file.text).toBe('one\ntwo\nthree\nmine!')
  })

  it('leaves alone what changed since it was looked at', async () => {
    await conflict()
    const seen = doc.theirsHash!
    file.set('newer')
    expect(await doc.keepMine(seen)).toBe('stale')
    expect(file.saves).toHaveLength(0)
    expect(doc).toMatchObject({ notice: { kind: 'changed' }, theirsHash: file.hash })
  })

  it('leaves alone what changes between the read and the write', async () => {
    await conflict()
    const release = file.holdSaves()
    const done = doc.keepMine(doc.theirsHash!)
    await arrive()
    expect(file.saves).toHaveLength(1)
    file.set('newer')
    release()
    expect(await done).toBe('stale')
    expect(file.text).toBe('newer')
    expect(doc.theirsHash).toBe(file.hash)
  })

  it('writes in the encoding and line ends the file has now', async () => {
    await opened()
    typeAtEnd(doc, 'mine')
    file.encoding = 'big5'
    file.eol = 'crlf'
    file.set('theirs')
    await heard()
    expect(await doc.keepMine(doc.theirsHash!)).toBe('saved')
    expect(lastSave()).toMatchObject({ encoding: 'big5', eol: 'crlf' })
    expect(doc).toMatchObject({ encoding: 'big5', eol: 'crlf' })
  })

  for (const [code, status, detail, next] of [
    ['PERMISSION_DENIED', 400, undefined, { kind: 'failed', detail: 'PERMISSION_DENIED' }],
    ['DISK_FULL', 507, undefined, { kind: 'failed', detail: 'DISK_FULL' }],
    ['IN_USE', 409, undefined, { kind: 'failed', detail: 'IN_USE' }],
    ['WEIRD', 500, undefined, { kind: 'failed', detail: 'FAILED' }],
    ['UNENCODABLE', 400, '😀', { kind: 'unencodable', detail: '😀' }],
  ] as const) {
    it(`${code}: still changed, and says why`, async () => {
      await conflict()
      const { theirsHash } = doc
      file.failSaves(code, status, detail)
      expect(await doc.keepMine(theirsHash!)).toBe('failed')
      expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed', next }), theirsHash })
      expect(file.text).toBe('one\n2\nthree\n')
      const { length } = file.saves
      typeAtEnd(doc, '!')
      await vi.advanceTimersByTimeAsync(60_000)
      expect(file.saves).toHaveLength(length)
      file.failSaves(null)
      expect(await doc.keepMine(theirsHash!)).toBe('saved')
      expect(doc).toMatchObject(SAVED)
    })
  }
})

describe('choosing more than once', () => {
  it('while a save is on its way: only one writes at a time', async () => {
    await conflict('theirs')
    const seen = doc.theirsHash!
    const release = file.holdSaves()
    const first = doc.keepMine(seen)
    await arrive()
    const others = [doc.keepMine(seen), doc.useTheirs(), doc.retry(), doc.keepMine(seen)]
    typeAtEnd(doc, '!')
    release()
    expect(await first).toBe('saved')
    await Promise.all(others)
    await pause()
    expect(file.saves).toHaveLength(2)
    expect(file.text).toBe('one\ntwo\nthree\nmine!')
    expect(doc).toMatchObject(SAVED)
  })
})

describe('a choice made before the page knew better', () => {
  /** 😀 cannot be saved, and what was typed after it is on its way. */
  async function saving() {
    await opened('ab', { encoding: 'big5' })
    typeAtEnd(doc, '😀')
    await pause()
    expect(doc.notice?.kind).toBe('unencodable')
    typeAtEnd(doc, 'c')
    const release = file.holdSaves()
    await pause()
    return release
  }

  it('keepMine is not about what is typed after discarding mine', async () => {
    await conflict('theirs')
    const release = file.holdReads()
    const kept = doc.keepMine(doc.theirsHash!)
    await arrive()
    doc.discard()
    typeAtEnd(doc, 'new')
    release()
    expect(await kept).toBe('stale')
    await pause()
    expect(file.text).toBe('theirs')
    expect(doc.text()).toContain('new')
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
  })

  it('nor is converting, while it waits for a save', async () => {
    const release = await saving()
    const done = doc.convertToUtf8()
    doc.discard()
    typeAtEnd(doc, 'new')
    release()
    await done
    await pause()
    expect(file).toMatchObject({ text: 'abnew', encoding: 'big5' })
    expect(doc).toMatchObject(SAVED)
  })

  it('useTheirs does not drop what is typed after it', async () => {
    await conflict('theirs')
    const release = file.holdReads()
    const done = doc.useTheirs()
    await arrive()
    typeAtEnd(doc, '!')
    release()
    await done
    expect(doc.text()).toBe('one\ntwo\nthree\nmine!')
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
    await doc.useTheirs()
    expect(doc.text()).toBe('theirs')
  })

  it('saveAgain twice makes the file once', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    file.remove()
    await heard()
    const release = file.holdSaves()
    const both = [doc.saveAgain(), doc.saveAgain()]
    typeAtEnd(doc, '!')
    // There and deleted once more, before the first of the two is written.
    file.set('other')
    await heard()
    file.remove()
    await heard()
    release()
    await Promise.all(both)
    await pause()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves.filter((s) => (s as SaveBody).base === null)).toHaveLength(1)
    expect(file.text).toBe('base mine!')
    expect(doc).toMatchObject(SAVED)
  })

  it('saveAgain with nothing unsaved is not about what is typed after it', async () => {
    await opened('ab')
    file.remove()
    await heard()
    const release = file.holdReads()
    const reading = doc.reopenWith('big5')
    await arrive()
    const done = doc.saveAgain()
    typeAtEnd(doc, 'c')
    release()
    await Promise.all([reading, done])
    await pause()
    expect(file.there).toBe(false)
    expect(doc.notice).toEqual({ kind: 'deleted' })
  })

  it('converting does not write over what others wrote meanwhile', async () => {
    const release = await saving()
    const done = doc.convertToUtf8()
    file.set('theirs')
    release()
    await done
    await pause()
    expect(file).toMatchObject({ text: 'theirs', encoding: 'big5' })
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
    // Now that it is seen, it is for the user to say.
    await doc.convertToUtf8()
    expect(file).toMatchObject({ text: 'ab😀c', encoding: 'utf-8' })
  })

  for (const [name, choose] of [
    ['converting', () => doc.convertToUtf8()],
    ['saveAgain', () => doc.saveAgain()],
  ] as const) {
    it(`${name} does not make a file again that was deleted meanwhile`, async () => {
      const release = await saving()
      const done = choose()
      file.remove()
      release()
      await done
      await pause()
      expect(file.there).toBe(false)
      expect(file.saves).toHaveLength(2)
      expect(doc.notice).toEqual({ kind: 'deleted' })
    })
  }
})

describe('using theirs', () => {
  it('theirs is what the disk has', async () => {
    await conflict('theirs')
    expect(await doc.theirs()).toEqual({ text: 'theirs', hash: file.hash })
    file.set('newer')
    expect(await doc.theirs()).toEqual({ text: 'newer', hash: file.hash })
    expect(doc.theirsHash).toBe(file.hash)
  })

  it('theirs that cannot be read is empty, and the notice says why', async () => {
    await conflict('theirs')
    file.failReads('FILE_UNREADABLE')
    expect(await doc.theirs()).toEqual({ text: '', hash: '' })
    expect(doc.notice).toEqual({ kind: 'changed', next: { kind: 'failed', detail: 'FAILED' } })
    file.failReads(null)
    file.remove()
    expect(await doc.theirs()).toEqual({ text: '', hash: '' })
    expect(doc.notice).toEqual({ kind: 'deleted' })
  })

  it('deleted while it is read for comparing, it is deleted', async () => {
    await conflict('theirs')
    const release = file.holdReads()
    const reading = doc.theirs()
    file.remove()
    await heard()
    expect(doc.notice).toEqual({ kind: 'deleted' })
    release()
    await reading
    await vi.advanceTimersByTimeAsync(60_000)
    expect(doc.notice).toEqual({ kind: 'deleted' })
  })

  it('shows it, forgets mine, and saving goes on', async () => {
    await conflict('theirs')
    const { rev } = doc
    await doc.useTheirs()
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject({ ...SAVED, rev: rev + 1 })
    expect(undoDepth(doc.state!)).toBe(0)
    typeAtEnd(doc, '!')
    await pause()
    expect(file.text).toBe('theirs!')
  })
})

describe('deleted while something is unsaved', () => {
  async function deleted() {
    await opened('base')
    typeAtEnd(doc, ' mine')
    file.remove()
    await heard()
  }

  it('is not made again by itself', async () => {
    await deleted()
    expect(doc).toMatchObject(stuckOn({ kind: 'deleted' }))
    typeAtEnd(doc, '!')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(0)
  })

  it('found out by the save, the same', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    file.remove()
    await pause()
    expect(doc).toMatchObject(stuckOn({ kind: 'deleted' }))
    expect(file.there).toBe(false)
  })

  it('back as it was, saving goes on; back as another, others changed it', async () => {
    await deleted()
    file.set('base')
    await heard()
    expect(doc).toMatchObject({ notice: null, stuck: false })
    await pause()
    expect(file.text).toBe('base mine')
    expect(doc).toMatchObject(SAVED)

    typeAtEnd(doc, '!')
    file.remove()
    await heard()
    file.set('other')
    await heard()
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
    expect(file.text).toBe('other')
  })

  it('back as it was before the watch heard of it, saving goes on', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    file.remove()
    expect(await doc.flush()).toBe(false)
    expect(doc).toMatchObject(stuckOn({ kind: 'deleted' }))
    file.restore()
    await heard()
    await pause()
    expect(file.text).toBe('base mine')
    expect(doc).toMatchObject(SAVED)
  })

  it('there for a moment only a read saw, and deleted again: deleted', async () => {
    await deleted()
    file.set('other')
    await doc.theirs()
    expect(doc).toMatchObject(stuckOn({ kind: 'changed' }))
    file.remove()
    await heard()
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'deleted' }), theirsHash: null })
  })

  for (const again of [false, true]) {
    const name = again ? 'deleted once more meanwhile, it is' : 'it is not deleted'
    it(`said again to be gone while saveAgain is on its way: ${name}`, async () => {
      await deleted()
      const release = file.holdSaves()
      const done = doc.saveAgain()
      await heard()
      const releaseReads = file.holdReads()
      release()
      await done
      expect(file.there).toBe(true)
      releaseReads()
      if (again) file.remove()
      typeAtEnd(doc, '!')
      await (again ? heard() : pause())
      if (again) {
        expect(doc.notice).toEqual({ kind: 'deleted' })
      } else {
        expect(file.text).toBe('base mine!')
        expect(doc).toMatchObject(SAVED)
      }
    })
  }

  it('nothing is read while the disk is as it is known to be', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    await pause()
    typeAtEnd(doc, '!')
    file.failSaves('DISK_FULL', 507)
    await pause()
    const reads = file.reads.length
    for (let i = 0; i < 5; i++) await heard()
    await vi.advanceTimersByTimeAsync(120_000)
    expect(file.reads).toHaveLength(reads)
    file.remove()
    await heard()
    for (let i = 0; i < 5; i++) await heard()
    expect(file.reads).toHaveLength(reads)
  })

  it('saveAgain makes it, as it was', async () => {
    await opened('base', { encoding: 'utf-16le', eol: 'crlf', bom: true })
    typeAtEnd(doc, ' mine')
    file.remove()
    await heard()
    await doc.saveAgain()
    expect(lastSave()).toMatchObject({
      base: null,
      bom: true,
      encoding: 'utf-16le',
      eol: 'crlf',
      changes: [{ from: 0, to: 0, insert: 'base mine' }],
    })
    expect(file.text).toBe('base mine')
    expect(doc).toMatchObject(SAVED)
  })

  it('saveAgain leaves alone a file that is there again', async () => {
    await deleted()
    file.set('other')
    await doc.saveAgain()
    expect(file.text).toBe('other')
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
  })

  for (const [code, detail, next] of [
    ['DISK_FULL', undefined, { kind: 'failed', detail: 'DISK_FULL' }],
    ['UNENCODABLE', '😀', { kind: 'unencodable', detail: '😀' }],
  ] as const) {
    it(`saveAgain, ${code}: still deleted, and says why`, async () => {
      await deleted()
      file.failSaves(code, 400, detail)
      await doc.saveAgain()
      expect(doc).toMatchObject(stuckOn({ kind: 'deleted', next }))
      expect(file.there).toBe(false)
      const { length } = file.saves
      typeAtEnd(doc, '!')
      await vi.advanceTimersByTimeAsync(60_000)
      expect(file.saves).toHaveLength(length)
      file.failSaves(null)
      await doc.saveAgain()
      expect(file.text).toBe('base mine!')
      expect(doc).toMatchObject(SAVED)
    })
  }

  it('discard goes back to the content it had', async () => {
    await deleted()
    const { rev } = doc
    doc.discard()
    expect(doc.text()).toBe('base')
    expect(doc).toMatchObject({ notice: null, stuck: false, rev: rev + 1 })
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.there).toBe(false)
    file.set('new')
    await heard()
    expect(doc.text()).toBe('new')
  })

  it('discard while a save is on its way that others were faster than shows theirs', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    const release = file.holdSaves()
    await pause()
    doc.discard()
    file.set('theirs')
    release()
    await arrive()
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject(SAVED)
  })

  it('discard while keepMine reads: nothing is written over theirs', async () => {
    await conflict('theirs')
    const release = file.holdReads()
    const kept = doc.keepMine(doc.theirsHash!)
    await arrive()
    doc.discard()
    release()
    expect(await kept).toBe('stale')
    await pause()
    expect(file).toMatchObject({ text: 'theirs', saves: [] })
    expect(doc.text()).toBe('theirs')
  })

  it('discard after a read that failed reads again: others may have changed the file', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    file.failReads('FILE_UNREADABLE')
    file.set('theirs')
    await heard()
    expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail: 'FAILED' }))
    file.failReads(null)
    doc.discard()
    await arrive()
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject(SAVED)
  })

  it('undone after a read that failed, it is read again too', async () => {
    await opened('base')
    typeAtEnd(doc, '!')
    file.failReads('FILE_UNREADABLE')
    file.set('theirs')
    await heard()
    file.failReads(null)
    edit(doc, 4, 5, '')
    await pause()
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject(SAVED)
  })

  for (const [name, change, expected] of [
    ['write', () => file.set('theirs'), 'theirs'],
    ['delete it', () => file.remove(), 'base'],
  ] as const) {
    it(`discarded words being taken out again when others ${name}: nothing to decide`, async () => {
      await opened('base')
      const release = file.holdSaves()
      typeAtEnd(doc, ' mine')
      await pause()
      doc.discard()
      release()
      const hold = file.holdSaves()
      await arrive()
      expect(file.text).toBe('base mine')
      expect(file.saves).toHaveLength(2)
      change()
      hold()
      await arrive()
      await heard()
      expect(doc.text()).toBe(expected)
      expect(doc).toMatchObject(SAVED)
      await vi.advanceTimersByTimeAsync(20_000)
      expect(file.saves).toHaveLength(2)
      file.set('later')
      await heard()
      expect(doc.text()).toBe('later')
    })
  }

  it('words typed after discarding are the user\'s own again', async () => {
    await opened('base')
    const release = file.holdSaves()
    typeAtEnd(doc, ' mine')
    await pause()
    doc.discard()
    typeAtEnd(doc, '!')
    file.set('theirs')
    release()
    await pause()
    expect(doc.text()).toBe('base!')
    expect(doc).toMatchObject({ ...stuckOn({ kind: 'changed' }), theirsHash: file.hash })
  })

  describe('discard while keepMine writes: the file goes back to theirs', () => {
    /** `keepMine` is on its way over `theirs`, and mine was discarded. */
    async function discarded() {
      await opened('base')
      typeAtEnd(doc, ' mine')
      file.eol = 'crlf'
      file.set('theirs')
      await heard()
      const release = file.holdSaves()
      const kept = doc.keepMine(doc.theirsHash!)
      await arrive()
      doc.discard()
      expect(doc.text()).toBe('theirs')
      return { release, kept }
    }
    async function ends(text: string) {
      await vi.advanceTimersByTimeAsync(20_000)
      expect(file).toMatchObject({ text, eol: 'crlf' })
      expect(doc.text()).toBe(text)
      expect(doc).toMatchObject(SAVED)
    }

    it('when it was written', async () => {
      const { release, kept } = await discarded()
      release()
      await kept
      await ends('theirs')
    })

    it('when it was written without an answer', async () => {
      const { release, kept } = await discarded()
      file.loseSaves('written')
      release()
      await kept
      expect(file.text).toBe('base mine')
      file.loseSaves(null)
      await ends('theirs')
    })

    it('when it was refused', async () => {
      const { release, kept } = await discarded()
      file.failSaves('DISK_FULL', 507)
      release()
      await kept
      file.failSaves(null)
      await ends('theirs')
    })

    it('when others wrote once more', async () => {
      const { release, kept } = await discarded()
      file.set('newer')
      release()
      await kept
      await ends('newer')
    })

    it('with what is typed after it', async () => {
      const { release, kept } = await discarded()
      typeAtEnd(doc, '!')
      release()
      await kept
      await ends('theirs!')
    })
  })

  it('discard after keepMine got no answer brings theirs back', async () => {
    await opened('base')
    typeAtEnd(doc, ' mine')
    file.set('theirs')
    await heard()
    file.loseSaves('written')
    expect(await doc.keepMine(doc.theirsHash!)).toBe('failed')
    doc.discard()
    file.loseSaves(null)
    await vi.advanceTimersByTimeAsync(20_000)
    expect(file.text).toBe('theirs')
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject(SAVED)
  })

  it('discard of a file others changed shows theirs', async () => {
    await conflict('theirs')
    doc.discard()
    await arrive()
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject(SAVED)
  })
})

describe('a character its encoding cannot hold', () => {
  beforeEach(async () => {
    await opened('ab', { encoding: 'big5' })
    typeAtEnd(doc, '😀')
    await pause()
  })

  it('is named; each change is tried, and without it all is saved', async () => {
    expect(doc).toMatchObject(stuckOn({ kind: 'unencodable', detail: '😀' }))
    expect(file.text).toBe('ab')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(1)
    typeAtEnd(doc, 'c')
    await vi.advanceTimersByTimeAsync(999)
    expect(file.saves).toHaveLength(1)
    await pause()
    expect(file.saves).toHaveLength(2)
    expect(doc.stuck).toBe(true)
    edit(doc, 2, 4, '')
    await pause()
    expect(file).toMatchObject({ text: 'abc', encoding: 'big5' })
    expect(doc).toMatchObject(SAVED)
  })

  it('converted to UTF-8, the file holds it', async () => {
    await doc.convertToUtf8()
    expect(lastSave()).toMatchObject({ convert: 'utf-8', encoding: 'big5' })
    expect(file).toMatchObject({ text: 'ab😀', encoding: 'utf-8' })
    expect(doc).toMatchObject({ ...SAVED, encoding: 'utf-8' })
  })
})

describe('a save that fails', () => {
  for (const [code, status, detail] of [
    ['PERMISSION_DENIED', 400, 'PERMISSION_DENIED'],
    ['DISK_FULL', 507, 'DISK_FULL'],
    ['IN_USE', 409, 'IN_USE'],
    ['FAILED', 500, 'FAILED'],
    ['BAD_REQUEST', 400, 'FAILED'],
    ['PAYLOAD_TOO_LARGE', 413, 'FAILED'],
  ] as const) {
    it(`${code}: says so until it is saved, and typing tries again`, async () => {
      await opened('ab')
      file.failSaves(code, status)
      typeAtEnd(doc, 'c')
      await pause()
      expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail }))
      await vi.advanceTimersByTimeAsync(60_000)
      expect(file.saves).toHaveLength(1)

      file.failSaves(null)
      typeAtEnd(doc, 'd')
      const release = file.holdSaves()
      await pause()
      expect(file.saves).toHaveLength(2)
      expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail }))
      release()
      await arrive()
      expect(file.text).toBe('abcd')
      expect(doc).toMatchObject(SAVED)
    })
  }

  it('an older failure does not hold back words that only a read got in the way of', async () => {
    await opened('ab')
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await pause()
    file.failSaves(null)
    file.failReads('FILE_UNREADABLE')
    file.set('theirs')
    typeAtEnd(doc, 'd')
    await pause()
    expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail: 'FAILED' }))
    file.failReads(null)
    file.set('ab')
    await heard()
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject(SAVED)
  })

  it('what was typed while the save that fails was on its way is tried', async () => {
    await opened('ab')
    const release = file.holdSaves()
    typeAtEnd(doc, 'c')
    await pause()
    typeAtEnd(doc, 'd')
    await pause()
    file.failSaves('DISK_FULL', 507)
    release()
    await arrive()
    expect(file.saves).toHaveLength(2)
    expect(lastSave().changes).toEqual([{ from: 2, to: 2, insert: 'cd' }])
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(2)
  })

  it('undone, the failure is over: what is typed next was not tried yet', async () => {
    await opened('ab')
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await pause()
    edit(doc, 2, 3, '')
    expect(doc).toMatchObject(SAVED)
    typeAtEnd(doc, 'd')
    expect(doc).toMatchObject({ status: 'saving', notice: null, stuck: false })
    await pause()
    expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail: 'DISK_FULL' }))
  })

  it('undone, the failure of what was chosen is over too', async () => {
    await conflict('theirs')
    file.failSaves('DISK_FULL', 507)
    await doc.keepMine(doc.theirsHash!)
    const end = doc.state!.doc.length
    edit(doc, end - 4, end, '')
    typeAtEnd(doc, 'd')
    expect(doc.notice).toEqual({ kind: 'changed' })
  })

  it('retry tries at once', async () => {
    await opened('ab')
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await pause()
    file.failSaves(null)
    await doc.retry()
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject(SAVED)
  })

  for (const lock of ['hub', 'trash'] as const) {
    it(`the Hub's own file (${lock}): not to be edited any more, the words stay`, async () => {
      await opened('ab')
      typeAtEnd(doc, 'c')
      file.lock = lock
      await pause()
      expect(doc).toMatchObject({
        ...stuckOn({ kind: 'failed', detail: 'FAILED' }),
        readonly: lock,
      })
      expect(doc.text()).toBe('abc')
      await vi.advanceTimersByTimeAsync(60_000)
      expect(file.saves).toHaveLength(1)
    })
  }

  it('its access changed with nothing unsaved: only that is said', async () => {
    await opened('ab')
    file.lock = 'hub'
    file.touch()
    await heard()
    expect(doc).toMatchObject({ readonly: 'hub', notice: null, stuck: false })
  })

  for (const [name, text] of [
    ['binary', '\0'],
    ['larger than can be edited', 'x'.repeat(64 * MIB + 1)],
  ] as const) {
    it(`the file became ${name}: the words stay`, async () => {
      await opened('ab')
      typeAtEnd(doc, 'c')
      file.set(text)
      await heard()
      expect(doc).toMatchObject({
        phase: 'ready',
        ...stuckOn({ kind: 'failed', detail: 'FAILED' }),
      })
      expect(doc.text()).toBe('abc')
      // As it was: what was in the way is gone.
      file.set('ab')
      await heard()
      expect(doc).toMatchObject({ notice: null, stuck: false })
      await pause()
      expect(file.text).toBe('abc')
      expect(doc).toMatchObject(SAVED)
    })
  }
})

describe('a save refused as changed', () => {
  it('the file cannot be read any more: tried once for each time something is typed', async () => {
    await opened('ab')
    typeAtEnd(doc, 'c')
    file.set('\0')
    await pause()
    expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail: 'FAILED' }))
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(1)
    typeAtEnd(doc, 'd')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(2)
    expect(doc.text()).toBe('abcd')
  })

  it('nobody having changed it: tried once more, then said', async () => {
    await opened('ab')
    file.failSaves('CHANGED', 409)
    typeAtEnd(doc, 'c')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(2)
    expect(doc).toMatchObject(stuckOn({ kind: 'failed', detail: 'FAILED' }))
    file.failSaves(null)
    await doc.retry()
    expect(doc).toMatchObject(SAVED)
  })
})

describe('another encoding', () => {
  it('converted without an answer, it is the same file', async () => {
    await opened('中', { encoding: 'big5' })
    await doc.reopenWith('big5')
    typeAtEnd(doc, '😀')
    await pause()
    file.loseSaves('written')
    await doc.convertToUtf8()
    expect(file).toMatchObject({ text: '中😀', encoding: 'utf-8' })
    file.loseSaves(null)
    await vi.advanceTimersByTimeAsync(5000)
    await arrive()
    expect(doc).toMatchObject({ ...SAVED, encoding: 'utf-8' })
    file.set('中')
    await heard()
    expect(file.reads.at(-1)).not.toHaveProperty('encoding')
    expect(doc.text()).toBe('中')
  })

  it('converting a file others just changed shows theirs first', async () => {
    await opened('ab', { encoding: 'big5' })
    file.set('theirs')
    await doc.convertToUtf8()
    expect(doc.text()).toBe('theirs')
    expect(doc).toMatchObject({ notice: null, stuck: false })
    expect(file).toMatchObject({ text: 'theirs', encoding: 'big5' })
  })

  it('read again when it is back, it can be edited again', async () => {
    await opened('ab')
    file.remove()
    await heard()
    file.set('new')
    await doc.reopenWith('big5')
    typeAtEnd(doc, '!')
    await pause()
    expect(file.text).toBe('new!')
    expect(doc).toMatchObject(SAVED)
  })


  it('what is unsaved is saved first, and the pick stays', async () => {
    await opened('ab')
    typeAtEnd(doc, 'c')
    await doc.reopenWith('big5')
    expect(file.text).toBe('abc')
    expect(file.reads.at(-1)).toEqual({ path: PATH, encoding: 'big5' })
    expect(doc).toMatchObject({ ...SAVED, encoding: 'big5', rev: 1 })
    file.set('other')
    await heard()
    expect(file.reads.at(-1)).toMatchObject({ encoding: 'big5' })

    await doc.convertToUtf8()
    file.set('another')
    await heard()
    expect(file.reads.at(-1)).not.toHaveProperty('encoding')
  })

  it('nothing happens while something cannot be saved', async () => {
    await opened('ab')
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await pause()
    const { length } = file.reads
    await doc.reopenWith('big5')
    expect(file.reads).toHaveLength(length)
    expect(doc).toMatchObject({ encoding: 'utf-8', stuck: true })
    expect(doc.text()).toBe('abc')
  })

  it('what is typed while it is read is not lost', async () => {
    await opened('ab')
    const release = file.holdReads()
    const done = doc.reopenWith('big5')
    await arrive()
    typeAtEnd(doc, 'c')
    release()
    await done
    expect(file.text).toBe('abc')
    expect(doc.text()).toBe('abc')
    expect(doc.encoding).toBe('big5')
  })
})
