// The editing state of a file from being opened to being forgotten (PRD-40): loading it, following
// what others do to it, and why it cannot be edited.
import { undoDepth } from '@codemirror/commands'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import { editOf, openEdit } from '../src/files/edit/edits'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { arrive, edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { box, filesChanged, openEvents } from './file-tab-helpers'
import { calls, lastSocket, useFakeCore } from './harness'

useFakeCore()

const PATH = '/w/a.txt'
const MIB = 1024 * 1024

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  resetKeepalive()
})
afterEach(() => {
  vi.useRealTimers()
})

/** The file open and read, the watch having said what there is. */
async function opened(path = PATH, m = 'local') {
  const doc = openEdit(m, path)
  await arrive()
  return doc
}

const EDITS = ['files', 'files-edit']
function machine(over: Partial<MachineView> = {}) {
  machinesState.list = [box({ features: EDITS, ...over })]
  machinesState.order = ['local', 'm1']
  machinesState.loaded = true
}

/** The watch hears that the file changed. */
async function heard(path = PATH) {
  filesChanged(path)
  await arrive()
}

const editCalls = () => calls.filter((c) => c.path.includes('/files/edit'))

describe('opening', () => {
  it('reads the file once and shows what it is', async () => {
    openEvents()
    const file = fakeFile(PATH, 'one\ntwo\n', { encoding: 'big5', eol: 'crlf' })
    const doc = openEdit('local', PATH)
    expect(doc.phase).toBe('loading')
    await arrive()
    expect(doc).toMatchObject({
      phase: 'ready',
      readonly: null,
      encoding: 'big5',
      eol: 'crlf',
      status: null,
      notice: null,
      stuck: false,
    })
    expect(doc.text()).toBe('one\ntwo\n')
    // The watch's first word is what there is already.
    expect(file.reads).toEqual([{ path: PATH }])
  })

  it('a file has one state, however it is spelled', async () => {
    expect(editOf('local', 'C:\\w\\a.txt')).toBeNull()
    fakeFile('C:\\w\\a.txt', 'x')
    const doc = await opened('C:\\w\\a.txt')
    expect(openEdit('local', 'C:\\w\\a.txt')).toBe(doc)
    expect(editOf('local', 'c:\\W\\A.txt')).toBeNull()
    // Known only later, as when the page was just loaded.
    machinesState.localOs = 'windows'
    expect(openEdit('local', 'c:/W/A.txt')).toBe(doc)
    expect(editOf('local', 'C:\\w\\a.txt')).toBe(doc)
    expect(editOf('m1', 'C:\\w\\a.txt')).toBeNull()
  })

  for (const [phase, make] of [
    ['not-text', (f: FakeFile) => f.set('\0')],
    ['too-big', (f: FakeFile) => f.set('x'.repeat(10 * MIB + 1))],
    ['failed', (f: FakeFile) => f.failReads('FILE_UNREADABLE')],
    ['failed', (f: FakeFile) => f.remove()],
  ] as const) {
    it(`${phase}: read again once the file changes`, async () => {
      openEvents()
      const file = fakeFile(PATH, '')
      make(file)
      const doc = await opened()
      expect(doc.phase).toBe(phase)
      expect(doc.state).toBeNull()
      const reads = file.reads.length
      await heard()
      expect(file.reads).toHaveLength(reads)
      file.failReads(null)
      file.set('text')
      await heard()
      expect(doc.phase).toBe('ready')
      expect(doc.text()).toBe('text')
    })
  }

  it('retry reads a file that could not be read', async () => {
    const file = fakeFile(PATH, 'x')
    file.failReads('FILE_UNREADABLE')
    const doc = await opened()
    file.failReads(null)
    const done = doc.retry()
    expect(doc.phase).toBe('loading')
    await done
    await arrive()
    expect(doc).toMatchObject({ phase: 'ready' })
  })

  it('is not read over and over while nothing answers', async () => {
    const file = fakeFile(PATH, 'x')
    file.loseReads(true)
    const doc = await opened()
    expect(doc.phase).toBe('loading')
    expect(file.reads.length).toBeLessThanOrEqual(2)
    expect(session.phase).toBe('ready')
  })

  it('waits for a machine that is offline', async () => {
    machine({ state: 'offline' })
    const file = fakeFile(PATH, 'x', {}, 'm1')
    const doc = await opened(PATH, 'm1')
    expect(doc.phase).toBe('loading')
    expect(file.reads).toHaveLength(0)
    machine()
    await arrive()
    expect(doc.phase).toBe('ready')
  })
})

describe('why it cannot be edited', () => {
  it('a Hub that cannot edit is not asked, until it is updated', async () => {
    for (const features of [['files'], []]) {
      machine({ features })
      const path = `/w/${features.length}`
      const file = fakeFile(path, 'x', {}, 'm1')
      const doc = await opened(path, 'm1')
      expect(doc).toMatchObject({ phase: 'ready', readonly: 'outdated', state: null })
      expect(editCalls()).toHaveLength(0)
      machine()
      await arrive()
      expect(doc).toMatchObject({ phase: 'ready', readonly: null })
      expect(doc.text()).toBe('x')
      // And it is watched from now on.
      file.set('y')
      await vi.advanceTimersByTimeAsync(30_000)
      expect(doc.text()).toBe('y')
      calls.length = 0
    }
  })

  for (const [readonly, over] of [
    ['hub', { lock: 'hub', writable: false, readable: false }],
    ['trash', { lock: 'trash' }],
    ['denied', { writable: false, readable: false }],
    ['unreadable', { readable: false }],
  ] as const) {
    it(`${readonly}: shown, and typing does nothing`, async () => {
      fakeFile(PATH, 'x', over)
      const doc = await opened()
      expect(doc).toMatchObject({ phase: 'ready', readonly })
      typeAtEnd(doc, 'y')
      expect(doc.text()).toBe('x')
      expect(doc.status).toBeNull()
    })
  }

  it('follows what the file allows', async () => {
    openEvents()
    const file = fakeFile(PATH, 'x', { writable: false })
    const doc = await opened()
    file.writable = true
    file.touch()
    await heard()
    expect(doc).toMatchObject({ readonly: null, rev: 0 })
  })
})

describe('a file others change', () => {
  it('shows the new content, that cannot be undone to the old', async () => {
    openEvents()
    const file = fakeFile(PATH, 'x')
    const doc = await opened()
    const { rev } = doc
    file.set('theirs')
    await heard()
    expect(file.reads.at(-1)).toHaveProperty('known')
    expect(doc.text()).toBe('theirs')
    expect(doc.rev).toBe(rev + 1)
    expect(undoDepth(doc.state!)).toBe(0)
    expect(doc).toMatchObject({ status: null, notice: null, stuck: false })
  })

  it('nothing happens when only its time changed', async () => {
    openEvents()
    const file = fakeFile(PATH, 'x')
    const doc = await opened()
    const { state, rev } = doc
    file.touch()
    await heard()
    expect(file.reads).toHaveLength(2)
    expect(doc.state).toBe(state)
    expect(doc.rev).toBe(rev)
    await heard()
    expect(file.reads).toHaveLength(2)
  })

  it('a change that comes while it is read is read too', async () => {
    openEvents()
    const file = fakeFile(PATH, '1')
    const doc = await opened()
    file.set('2')
    const release = file.holdReads()
    await heard()
    file.set('3')
    await heard()
    release()
    await arrive()
    expect(doc.text()).toBe('3')
  })

  it('too big for others to have made it, and small again', async () => {
    openEvents()
    const file = fakeFile(PATH, 'x')
    const doc = await opened()
    file.set('x'.repeat(10 * MIB + 1))
    await heard()
    expect(file.reads.at(-1)).not.toHaveProperty('editing')
    expect(doc).toMatchObject({ phase: 'too-big', state: null })
    file.set('small')
    await heard()
    expect(doc.phase).toBe('ready')
    expect(doc.text()).toBe('small')
  })

  it('gone, nothing is said; back, it is read again', async () => {
    openEvents()
    const file = fakeFile(PATH, 'x')
    const doc = await opened()
    file.remove()
    await heard()
    expect(doc).toMatchObject({ phase: 'ready', notice: null, stuck: false })
    file.set('new')
    await heard()
    expect(doc.text()).toBe('new')
  })

  it('on another machine too', async () => {
    openEvents()
    machine()
    const file = fakeFile(PATH, 'x', {}, 'm1')
    const doc = await opened(PATH, 'm1')
    file.set('y')
    lastSocket().serverSend({
      machine: 'm1',
      seq: 1,
      type: 'files.changed',
      session: null,
      data: { paths: [PATH] },
    })
    await arrive()
    expect(doc.text()).toBe('y')
  })

  it('moving the cursor is not typing', async () => {
    fakeFile(PATH, 'abc')
    const doc = await opened()
    const tr = doc.state!.update({ selection: { anchor: 2 } })
    doc.update(tr.state, tr.changes)
    expect(doc.state!.selection.main.anchor).toBe(2)
    expect(doc.status).toBeNull()
    edit(doc, 0, 1, 'X')
    expect(doc.text()).toBe('Xbc')
  })
})
