// The editing state of a file from being opened to being forgotten (PRD-40): loading it, following
// what others do to it, and why it cannot be edited.
import { undoDepth } from '@codemirror/commands'
import { ChangeSet } from '@codemirror/state'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { computed, effectScope } from 'vue'
import type { MachineView } from '../src/api'
import { resetKeepalive, type SaveBody } from '../src/files/edit/api'
import { type Draft, restoreEdit, setDraftHooks, setKept } from '../src/files/edit/draftHooks'
import { type EditDoc, editOf, openEdit, stuckOn } from '../src/files/edit/edits'
import { type Conditions, type Notice, noticeOf } from '../src/files/edit/notice'
import { lockState } from '../src/lock'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { resetSessions } from '../src/sessions'
import { insertTab, tabKey, takeTab, type Tab } from '../src/workspace/tabs'
import { arrive, edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { box, filesChanged, openEvents } from './file-tab-helpers'
import { answer, calls, lastSocket, state, useFakeCore } from './harness'

useFakeCore()

const PATH = '/w/a.txt'
const MIB = 1024 * 1024
const AUTH = 'GET /api/auth/state'

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  resetKeepalive()
  answer(AUTH, state(true, true))
})
afterEach(() => {
  setDraftHooks(null)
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

  describe('its Hub replaced by one that cannot edit, with words unsaved', () => {
    const OUTDATED = {
      phase: 'ready',
      readonly: 'outdated',
      state: null,
      status: null,
      notice: null,
      stuck: false,
    }
    let doc: EditDoc
    let file: FakeFile
    async function replaced(sent: boolean) {
      machine()
      file = fakeFile(PATH, 'ab', {}, 'm1')
      doc = await opened(PATH, 'm1')
      typeAtEnd(doc, 'c')
      if (sent) {
        file.loseSaves('unwritten')
        await vi.advanceTimersByTimeAsync(1000)
        await arrive()
      }
      machine({ features: ['files'] })
      await arrive()
      expect(doc).toMatchObject({ readonly: null, notice: { kind: 'offline' } })
      expect(doc.text()).toBe('abc')
    }

    for (const sent of [false, true]) {
      it(`discarded${sent ? ', a save of them in doubt' : ''}: as opened there`, async () => {
        const cleared = vi.fn()
        setDraftHooks({ find: async () => null, changed: () => {}, cleared, moved: () => {} })
        await replaced(sent)
        expect(cleared).not.toHaveBeenCalled()
        doc.discard()
        expect(doc).toMatchObject(OUTDATED)
        expect(cleared).toHaveBeenCalledTimes(1)
        file.loseSaves(null)
        machine()
        await arrive()
        expect(doc).toMatchObject({ phase: 'ready', readonly: null })
        expect(doc.text()).toBe('ab')
      })
    }

    it('taken back by the user: the same', async () => {
      await replaced(false)
      edit(doc, 2, 3, '')
      await vi.advanceTimersByTimeAsync(1000)
      expect(doc).toMatchObject(OUTDATED)
    })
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

describe('a file opened while the Hub cannot be reached', () => {
  it('stays loading, and is read once it answers', async () => {
    const file = fakeFile(PATH, 'x')
    file.loseReads(true)
    answer(AUTH, 'network-error')
    const doc = await opened()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(doc.phase).toBe('loading')
    file.loseReads(false)
    answer(AUTH, state(true, true))
    await vi.advanceTimersByTimeAsync(5000)
    await arrive()
    expect(doc.phase).toBe('ready')
  })
})

describe('locking', () => {
  beforeEach(() => {
    session.signedIn = true
  })
  const lock = async (on: boolean) => {
    // What locking does to the rest of the page.
    if (on) resetSessions()
    lockState.locked = on
    await arrive()
  }

  it('a save refused as locked is no failure: it goes once unlocked', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    file.failSaves('LOCKED', 423)
    await vi.advanceTimersByTimeAsync(1000)
    await arrive()
    expect(lockState.locked).toBe(true)
    await lock(true)
    expect(doc).toMatchObject({ status: 'saving', notice: null, stuck: false })
    file.failSaves(null)
    const { length } = calls
    await vi.advanceTimersByTimeAsync(120_000)
    expect(calls).toHaveLength(length)
    await lock(false)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject({ status: 'saved', notice: null })
    expect(undoDepth(doc.state!)).toBeGreaterThan(0)
  })

  it('unlocked, the files are watched again', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    await lock(true)
    file.set('theirs')
    await lock(false)
    expect(doc.text()).toBe('theirs')
    openEvents()
    file.set('again')
    await heard()
    expect(doc.text()).toBe('again')
  })

  it('a machine not read again yet is not offline', async () => {
    machine()
    const file = fakeFile(PATH, 'ab', {}, 'm1')
    const doc = await opened(PATH, 'm1')
    typeAtEnd(doc, 'c')
    await lock(true)
    await lock(false)
    expect(doc).toMatchObject({ notice: null, stuck: false })
    machine()
    await vi.advanceTimersByTimeAsync(1000)
    await arrive()
    expect(file.text).toBe('abc')
  })
})

describe('the one notice', () => {
  const failed: Notice = { kind: 'failed', detail: 'FAILED' }
  const unencodable: Notice = { kind: 'unencodable', detail: '😀' }
  const none: Conditions = {
    unsaved: true,
    notKept: false,
    noHub: false,
    away: null,
    deleted: false,
    changed: false,
    attempt: null,
    failure: null,
    unread: null,
  }
  // In the order of decision 31.
  const order: [string, Partial<Conditions>][] = [
    ['no-hub', { noHub: true }],
    ['offline', { away: 'offline' }],
    ['deleted', { deleted: true }],
    ['changed', { changed: true }],
    ['unencodable', { failure: unencodable }],
    ['failed', { unread: failed }],
  ]
  for (const [i, [kind, condition]] of order.slice(0, -1).entries()) {
    const [below, other] = order[i + 1]!
    it(`${kind} comes before ${below}`, () => {
      expect(noticeOf({ ...none, ...other, ...condition })?.kind).toBe(kind)
      expect(noticeOf({ ...none, ...other })?.kind).toBe(below)
    })
  }

  it('is about unsaved words only, but for the Hub', () => {
    for (const [, condition] of order.slice(1)) {
      expect(noticeOf({ ...none, ...condition, unsaved: false, notKept: true })).toBeNull()
    }
    expect(noticeOf({ ...none, noHub: true, unsaved: false })).toEqual({ kind: 'no-hub' })
  })

  it('that the browser cannot keep the words comes on top of another', () => {
    expect(noticeOf({ ...none, notKept: true })).toBeNull()
    for (const [, condition] of order) {
      const c = { ...none, ...condition }
      expect(noticeOf({ ...c, notKept: true })).toEqual({ kind: 'cannot-keep', next: noticeOf(c) })
    }
    expect(noticeOf({ ...none, notKept: true, deleted: true, attempt: failed })).toEqual({
      kind: 'cannot-keep',
      next: { kind: 'deleted', next: failed },
    })
  })

  it('words the browser cannot keep, in a file others changed: mine can be kept', async () => {
    openEvents()
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    setKept('local', PATH, false)
    expect(doc.notice).toBeNull()
    file.set('theirs')
    await heard()
    expect(doc.notice).toEqual({ kind: 'cannot-keep', next: { kind: 'changed' } })
    expect(doc.theirsHash).toBe(file.hash)
    expect(await doc.keepMine(doc.theirsHash!)).toBe('saved')
    expect(file.text).toBe('abc')
    expect(doc.notice).toBeNull()
  })
})

describe('forgetting', () => {
  it('a closed tab forgets its file; locking forgets none; signing out all', async () => {
    const cleared: string[] = []
    setDraftHooks({
      find: async () => null,
      changed: () => {},
      cleared: (m, path) => cleared.push(`${m} ${path}`),
      moved: () => {},
    })
    machine()
    const tab = (m: string, path: string): Tab => ({ kind: 'file', machine: m, path })
    const all = [tab('local', '/w/1'), tab('local', '/w/2'), tab('m1', '/w/3')]
    for (const t of all) insertTab(t, null)
    session.signedIn = true
    const one = fakeFile('/w/1', 'x')
    fakeFile('/w/2', 'x')
    fakeFile('/w/3', 'x', {}, 'm1')
    const first = await opened('/w/1')
    const second = await opened('/w/2')
    await opened('/w/3', 'm1')

    typeAtEnd(first, 'y')
    takeTab(tabKey(all[0]!))
    await arrive()
    expect(editOf('local', '/w/1')).toBeNull()
    expect(cleared).toEqual(['local /w/1'])
    calls.length = 0
    await vi.advanceTimersByTimeAsync(30_000)
    expect(one.saves).toHaveLength(0)
    expect(calls.filter((c) => c.body?.includes('/w/1'))).toEqual([])

    lockState.locked = true
    await arrive()
    lockState.locked = false
    await arrive()
    expect(editOf('local', '/w/2')).toBe(second)

    machinesState.order = ['local']
    machinesState.list = []
    await arrive()
    expect(editOf('m1', '/w/3')).toBeNull()
    expect(cleared).toEqual(['local /w/1', 'm1 /w/3'])

    session.signedIn = false
    await arrive()
    expect(editOf('local', '/w/2')).toBeNull()
    expect(cleared).toHaveLength(3)
    for (const t of all) takeTab(tabKey(t))
  })
})

describe('how many files are stuck', () => {
  it('counts those of the machine, as they change', async () => {
    machine()
    const file = fakeFile('/w/1', 'x')
    fakeFile('/w/2', 'x')
    fakeFile('/w/3', 'x', {}, 'm1').failSaves('DISK_FULL', 507)
    const scope = effectScope()
    const count = scope.run(() => computed(() => [stuckOn('local'), stuckOn('m1')]))!
    expect(count.value).toEqual([0, 0])
    file.failSaves('DISK_FULL', 507)
    const doc = await opened('/w/1')
    typeAtEnd(await opened('/w/2'), 'y')
    typeAtEnd(await opened('/w/3', 'm1'), 'y')
    typeAtEnd(doc, 'y')
    expect(count.value).toEqual([0, 0])
    await vi.advanceTimersByTimeAsync(1000)
    await arrive()
    expect(count.value).toEqual([1, 1])
    file.failSaves(null)
    await doc.retry()
    expect(count.value).toEqual([0, 1])
    scope.stop()
  })
})

describe('drafts', () => {
  let found: Draft | null
  let log: string[]
  let now: (() => Draft) | null
  beforeEach(() => {
    found = null
    log = []
    now = null
    setDraftHooks({
      find: async () => found,
      changed: (_m, _path, get) => {
        log.push('changed')
        now = get
      },
      cleared: () => log.push('cleared'),
      moved: () => {},
    })
  })
  const json = (from: number, to: number, insert: string, length: number) =>
    ChangeSet.of({ from, to, insert }, length).toJSON()
  /** `ab` became `abc`. */
  const draft = (file: FakeFile, over: Partial<Draft> = {}): Draft => ({
    base: 'ab',
    baseHash: file.hash,
    encoding: 'utf-8',
    picked: false,
    bom: false,
    eol: 'lf',
    changes: json(2, 2, 'c', 2),
    sent: null,
    at: 1,
    ...over,
  })
  const pause = async () => {
    await vi.advanceTimersByTimeAsync(1000)
    await arrive()
  }

  it('are told of what is typed, sent and saved', async () => {
    const file = fakeFile(PATH, 'ab')
    const { hash } = file
    const doc = await opened()
    expect(log).toEqual([])
    typeAtEnd(doc, 'c')
    expect(log).toEqual(['changed'])
    expect(now!()).toMatchObject({
      base: 'ab',
      baseHash: hash,
      changes: json(2, 2, 'c', 2),
      sent: null,
      picked: false,
    })
    const release = file.holdSaves()
    await pause()
    expect(log).toEqual(['changed', 'changed'])
    expect(now!().sent).toEqual(json(2, 2, 'c', 2))
    typeAtEnd(doc, 'd')
    release()
    await arrive()
    expect(log).toHaveLength(4)
    expect(now!()).toMatchObject({
      base: 'abc',
      baseHash: file.hash,
      changes: json(3, 3, 'd', 3),
      sent: null,
    })
    await pause()
    expect(log.at(-1)).toBe('cleared')
    expect(log.filter((x) => x === 'cleared')).toHaveLength(1)
  })

  it('are told when the words are given up', async () => {
    openEvents()
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    doc.discard()
    expect(log.at(-1)).toBe('cleared')
    typeAtEnd(doc, 'c')
    file.set('theirs')
    await heard()
    expect(log.at(-1)).toBe('changed')
    await doc.useTheirs()
    expect(log.at(-1)).toBe('cleared')
  })

  it('are told when only a lost save was in doubt and the file cannot be read', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    file.loseSaves('unwritten')
    typeAtEnd(doc, 'c')
    await pause()
    edit(doc, 2, 3, '')
    expect(log.at(-1)).toBe('changed')
    file.failReads('FILE_UNREADABLE')
    await vi.advanceTimersByTimeAsync(5000)
    await arrive()
    expect(doc).toMatchObject({ phase: 'failed', status: 'saved', notice: null, stuck: false })
    expect(log.at(-1)).toBe('cleared')
  })

  it('found when a file is opened: it starts from them, without waiting for the disk', async () => {
    const file = fakeFile(PATH, 'ab')
    found = draft(file)
    const release = file.holdReads()
    const doc = openEdit('local', PATH)
    expect(doc.phase).toBe('loading')
    expect(file.reads).toHaveLength(0)
    await arrive()
    expect(doc).toMatchObject({ phase: 'ready', rev: 0, status: 'saving' })
    expect(doc.text()).toBe('abc')
    release()
    await arrive()
    expect(file.text).toBe('abc')
    expect(log.at(-1)).toBe('cleared')
  })

  it('without their base: put on the disk when it is still that content', async () => {
    const file = fakeFile(PATH, 'ab')
    found = draft(file, { base: null })
    const release = file.holdReads()
    const doc = await opened()
    expect(doc.phase).toBe('loading')
    expect(file.reads).toEqual([{ path: PATH, editing: '1' }])
    release()
    await arrive()
    expect(doc.text()).toBe('abc')
    expect(file.text).toBe('abc')
  })

  it('without their base, the disk having other content: given up', async () => {
    const file = fakeFile(PATH, 'other')
    found = draft(file, { base: null, baseHash: 'h0' })
    const doc = await opened()
    expect(doc.text()).toBe('other')
    expect(doc).toMatchObject({ notice: null, stuck: false })
    expect(log).toEqual(['cleared'])
    expect(file.saves).toHaveLength(0)
  })

  it('that cannot be kept say so above what else is wrong', async () => {
    const file = fakeFile(PATH, 'ab', { encoding: 'big5' })
    const doc = await opened()
    typeAtEnd(doc, '😀')
    await pause()
    const { notice } = doc
    expect(notice?.kind).toBe('unencodable')
    setKept('local', PATH, false)
    expect(doc.notice).toEqual({ kind: 'cannot-keep', next: notice })
    setKept('local', PATH, true)
    expect(doc.notice).toEqual(notice)
    expect(file.text).toBe('ab')
  })

  describe('restored', () => {
    it('need no view: compared with the disk, then saved', async () => {
      const file = fakeFile(PATH, 'ab')
      const { hash } = file
      const doc = restoreEdit('local', PATH, draft(file))
      expect(doc.text()).toBe('abc')
      expect(editOf('local', PATH)).toBe(doc)
      await arrive()
      expect(file.reads[0]).toEqual({ path: PATH, known: hash, editing: '1' })
      expect(file.text).toBe('abc')
    })

    it('or others changed the file', async () => {
      const file = fakeFile(PATH, 'theirs')
      const doc = restoreEdit('local', PATH, draft(file, { baseHash: 'h0' }))
      await arrive()
      expect(doc).toMatchObject({ notice: { kind: 'changed' }, theirsHash: file.hash })
      expect(file.saves).toHaveLength(0)
    })

    it('what was sent and is on the disk counts as saved, and the rest is saved', async () => {
      const file = fakeFile(PATH, 'abc')
      const doc = restoreEdit(
        'local',
        PATH,
        draft(file, {
          baseHash: 'h0',
          changes: json(2, 2, 'cd', 2),
          sent: json(2, 2, 'c', 2),
        }),
      )
      await arrive()
      expect(file.text).toBe('abcd')
      expect((file.saves[0] as SaveBody).changes).toEqual([{ from: 3, to: 3, insert: 'd' }])
      expect(doc).toMatchObject({ status: 'saved', notice: null })
    })

    it('ask with the encoding that was picked', async () => {
      const file = fakeFile(PATH, 'ab')
      const doc = restoreEdit('local', PATH, draft(file, { encoding: 'big5', picked: true }))
      await arrive()
      expect(file.reads[0]).toMatchObject({ encoding: 'big5' })
      expect(doc.encoding).toBe('big5')
    })

    it('leave alone a file that is open', async () => {
      const file = fakeFile(PATH, 'ab')
      const doc = await opened()
      typeAtEnd(doc, 'z')
      const { state: before, rev } = doc
      expect(restoreEdit('local', PATH, draft(file))).toBe(doc)
      expect(doc.state).toBe(before)
      expect(doc.rev).toBe(rev)
      expect(undoDepth(doc.state!)).toBe(1)
    })

    it('without their base wait for the disk', async () => {
      const file = fakeFile(PATH, 'ab')
      const doc = restoreEdit('local', PATH, draft(file, { base: null }))
      expect(doc.phase).toBe('loading')
      await arrive()
      expect(file.reads[0]).toEqual({ path: PATH, editing: '1' })
      expect(file.text).toBe('abc')
    })

    it('stay for a Hub that cannot edit yet', async () => {
      machine({ features: ['files'] })
      const file = fakeFile(PATH, 'ab', {}, 'm1')
      found = draft(file, { base: null })
      const doc = restoreEdit('m1', PATH, found)
      await arrive()
      expect(doc).toMatchObject({ readonly: 'outdated', state: null })
      expect(log).toEqual([])
      machine()
      await arrive()
      expect(file.text).toBe('abc')
    })
  })
})
