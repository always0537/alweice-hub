// Saving what is typed (PRD-40): when, one at a time, what each save holds, and what becomes of one
// whose answer is lost or that is refused.
import { redo, undo, undoDepth } from '@codemirror/commands'
import { ChangeSet, Text } from '@codemirror/state'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import { FETCH_BYTES } from '../src/files/api'
import { resetKeepalive, type SaveBody } from '../src/files/edit/api'
import { wireOf } from '../src/files/edit/changes'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { lockNow, lockState, startLockWatch } from '../src/lock'
import { session } from '../src/session'
import { arrive, edit, type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { filesChanged, openEvents } from './file-tab-helpers'
import { answer, calls, setTouchPrimary, state, useFakeCore } from './harness'

useFakeCore()

const PATH = '/w/a.txt'
const MIB = 1024 * 1024

const setVisibility = (v: 'visible' | 'hidden') => {
  Object.defineProperty(document, 'visibilityState', { value: v, configurable: true })
  document.dispatchEvent(new Event('visibilitychange'))
}

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  resetKeepalive()
})
afterEach(() => {
  setVisibility('visible')
  vi.useRealTimers()
})

async function opened(path = PATH) {
  const doc = openEdit('local', path)
  await arrive()
  return doc
}
const sent = (file: FakeFile, i = -1) => file.saves.at(i) as SaveBody
/** The time after which what was typed is saved, and the answers to it. */
async function pause() {
  await vi.advanceTimersByTimeAsync(1000)
  await arrive()
}
function undoOnce(doc: EditDoc, command = undo) {
  command({ state: doc.state!, dispatch: (tr) => doc.update(tr.state, tr.changes) })
}

describe('saving by itself', () => {
  it('a second after the last key, once', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    expect(doc.status).toBe('saving')
    await vi.advanceTimersByTimeAsync(600)
    typeAtEnd(doc, 'd')
    await vi.advanceTimersByTimeAsync(999)
    expect(file.saves).toHaveLength(0)
    await vi.advanceTimersByTimeAsync(1)
    expect(file.saves).toHaveLength(1)
    await arrive()
    expect(sent(file)).toMatchObject({
      path: PATH,
      encoding: 'utf-8',
      eol: 'lf',
      changes: [{ from: 2, to: 2, insert: 'cd' }],
    })
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject({ status: 'saved', notice: null, stuck: false })
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(1)
  })

  it('never a file nothing was typed in', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    expect(await doc.flush()).toBe(true)
    window.dispatchEvent(new Event('pagehide'))
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(0)
    expect(doc.status).toBeNull()
  })

  it('nor what was typed and taken back', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    edit(doc, 2, 3, '')
    expect(doc.status).toBe('saved')
    await pause()
    expect(file.saves).toHaveLength(0)
  })

  it('what is typed while a save is on its way goes in the next one', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    const release = file.holdSaves()
    typeAtEnd(doc, 'c')
    await pause()
    edit(doc, 0, 0, '1')
    await pause()
    edit(doc, 1, 1, '2')
    const flushed = doc.flush()
    await pause()
    expect(file.saves).toHaveLength(1)
    release()
    await arrive()
    expect(await flushed).toBe(true)
    expect(file.saves).toHaveLength(2)
    expect(sent(file).changes).toEqual([{ from: 0, to: 0, insert: '12' }])
    expect(sent(file).base).not.toBe(sent(file, 0).base)
    expect(file.text).toBe('12abc')
    expect(doc.status).toBe('saved')
  })

  it('its own save is not taken for a change by others', async () => {
    openEvents()
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    const reads = file.reads.length
    typeAtEnd(doc, 'c')
    await pause()
    filesChanged(PATH)
    await arrive()
    expect(file.reads).toHaveLength(reads)
    expect(doc.rev).toBe(0)
  })

  it('grown past 10 MB by typing, it goes on being edited', async () => {
    openEvents()
    const file = fakeFile(PATH, 'x')
    const doc = await opened()
    typeAtEnd(doc, 'y'.repeat(10 * MIB))
    await pause()
    expect(file.size).toBe(10 * MIB + 1)
    expect(doc).toMatchObject({ phase: 'ready', status: 'saved' })
    file.set('z'.repeat(10 * MIB + 2))
    filesChanged(PATH)
    await arrive()
    expect(file.reads.at(-1)).toMatchObject({ editing: '1' })
    expect(doc.phase).toBe('ready')
    expect(doc.state!.doc.length).toBe(10 * MIB + 2)
  })
})

describe('flush', () => {
  it('saves at once', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    expect(await doc.flush()).toBe(true)
    expect(file.text).toBe('abc')
    await pause()
    expect(file.saves).toHaveLength(1)
  })

  it('says so when it could not', async () => {
    const file = fakeFile(PATH, 'ab')
    file.failSaves('DISK_FULL', 507)
    const doc = await opened()
    typeAtEnd(doc, 'c')
    expect(await doc.flush()).toBe(false)
  })
})

describe('a save that is not simply answered', () => {
  it('lost but written: it counts, and the rest is saved', async () => {
    answer('GET /api/auth/state', state(true, true))
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    file.loseSaves('written')
    const release = file.holdSaves()
    typeAtEnd(doc, 'c')
    await pause()
    typeAtEnd(doc, 'd')
    file.loseSaves('written')
    release()
    await arrive()
    file.loseSaves(null)
    await vi.advanceTimersByTimeAsync(10_000)
    await arrive()
    expect(file.text).toBe('abcd')
    expect(sent(file).changes).toEqual([{ from: 3, to: 3, insert: 'd' }])
    expect(doc).toMatchObject({ status: 'saved', notice: null, rev: 0 })
  })

  it('refused as changed, the disk having what was sent or what is shown: it counts', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    const release = file.holdSaves()
    typeAtEnd(doc, 'c')
    await pause()
    typeAtEnd(doc, 'd')
    // The same request arrived twice: the first wrote it.
    file.set('abc')
    release()
    await pause()
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject({ status: 'saved', notice: null, rev: 0 })

    typeAtEnd(doc, 'e')
    file.set('abcde')
    const saves = file.saves.length
    expect(await doc.flush()).toBe(true)
    expect(file.saves).toHaveLength(saves + 1)
    expect(doc).toMatchObject({ status: 'saved', notice: null, rev: 0 })
  })

  it('counted differently by the core: the whole text goes once', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    file.failSaves('CHECK_FAILED', 409)
    const release = file.holdSaves()
    typeAtEnd(doc, 'c')
    await pause()
    release()
    await arrive()
    expect(file.saves).toHaveLength(2)
    expect(sent(file, 0)).not.toHaveProperty('full')
    expect(sent(file)).toMatchObject({ full: true, changes: [{ insert: 'abc' }] })
    // Refused again: not tried by itself.
    expect(doc).toMatchObject({
      status: 'not-saved',
      notice: { kind: 'failed', detail: 'FAILED' },
    })
    await vi.advanceTimersByTimeAsync(60_000)
    expect(file.saves).toHaveLength(2)

    typeAtEnd(doc, 'd')
    await pause()
    expect(file.saves).toHaveLength(4)
    file.failSaves(null)
    await doc.retry()
    expect(file.text).toBe('abcd')
    expect(doc).toMatchObject({ status: 'saved', notice: null })
  })

  it('counted differently once: nothing is said', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    // The disk is not what the core said: only the whole text gives what is shown.
    const { hash } = file
    Object.defineProperty(file, 'hash', { get: () => hash, configurable: true })
    file.text = 'other'
    typeAtEnd(doc, 'c')
    await pause()
    expect(file.saves).toHaveLength(2)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject({ status: 'saved', notice: null })
  })
})

describe('undo', () => {
  it('goes back past a save, and that is saved too', async () => {
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    const depth = undoDepth(doc.state!)
    await pause()
    expect(undoDepth(doc.state!)).toBe(depth)
    undoOnce(doc)
    expect(doc.text()).toBe('ab')
    await pause()
    expect(file.text).toBe('ab')
    undoOnce(doc, redo)
    await pause()
    expect(file.text).toBe('abc')
  })
})

describe('whole characters', () => {
  const wire = (before: string, from: number, to: number, insert: string) => {
    const a = Text.of(before.split('\n'))
    const changes = ChangeSet.of({ from, to, insert }, a.length)
    return wireOf(changes, a, changes.apply(a))
  }
  // 😀 is D83D DE00, 😁 is D83D DE01, 🀀 is D83C DC00.
  it('a change of half a character is one of the whole', () => {
    expect(wire('a😀b', 2, 3, '\ude01')).toEqual([{ from: 1, to: 3, insert: '😁' }])
    expect(wire('a😀b', 1, 2, '\ud83c')).toEqual([{ from: 1, to: 3, insert: '\ud83c\ude00' }])
    expect(wire('a😀b', 1, 1, '😁')).toEqual([{ from: 1, to: 1, insert: '😁' }])
    expect(wire('a😀b', 2, 2, '\ude01\ud83d')).toEqual([{ from: 1, to: 3, insert: '😁😀' }])
  })

  it('two changes in one character are one', () => {
    const a = Text.of(['a😀b'])
    const changes = ChangeSet.of(
      [
        { from: 1, to: 2, insert: '\ud83c' },
        { from: 2, to: 3, insert: '\udc00' },
      ],
      a.length,
    )
    expect(wireOf(changes, a, changes.apply(a))).toEqual([{ from: 1, to: 3, insert: '🀀' }])
    const apart = ChangeSet.of(
      [
        { from: 0, to: 1, insert: 'x' },
        { from: 3, to: 4, insert: 'y' },
      ],
      a.length,
    )
    expect(wireOf(apart, a, apart.apply(a))).toHaveLength(2)
  })
})

describe('leaving the page', () => {
  const inits = () =>
    vi
      .mocked(fetch)
      .mock.calls.filter(([, init]) => init?.method === 'PUT')
      .map(([, init]) => init!)
  const KB = 1024

  for (const [name, go] of [
    ['pagehide', () => window.dispatchEvent(new Event('pagehide'))],
    ['hidden', () => setVisibility('hidden')],
  ] as const) {
    it(`${name}: each file with something unsaved is saved before it returns`, async () => {
      const files = ['/w/1', '/w/2', '/w/3'].map((p) => fakeFile(p, ''))
      const [one, two] = await Promise.all(['/w/1', '/w/2', '/w/3'].map(opened))
      typeAtEnd(one!, 'x'.repeat(40 * KB))
      typeAtEnd(two!, 'y'.repeat(40 * KB))
      go()
      // Together they are more than a browser takes with `keepalive`.
      expect(inits().map((i) => i.keepalive === true)).toEqual([true, false])
      await arrive()
      expect(files.map((f) => f.text.length)).toEqual([40 * KB, 40 * KB, 0])
      // What came back leaves its room to the next.
      typeAtEnd(two!, 'y')
      go()
      expect(inits().at(-1)!.keepalive).toBe(true)
      await arrive()
    })
  }

  it('one still on its way counts too', async () => {
    const files = ['/w/1', '/w/2'].map((p) => fakeFile(p, ''))
    const [one, two] = await Promise.all(['/w/1', '/w/2'].map(opened))
    const release = files[0]!.holdSaves()
    typeAtEnd(one!, 'x'.repeat(40 * KB))
    setVisibility('hidden')
    typeAtEnd(two!, 'y'.repeat(40 * KB))
    window.dispatchEvent(new Event('pagehide'))
    expect(inits().map((i) => i.keepalive === true)).toEqual([true, false])
    release()
    await arrive()
  })

  it('a file too large for it goes all the same', async () => {
    const file = fakeFile(PATH, '')
    const doc = await opened()
    typeAtEnd(doc, 'x'.repeat(FETCH_BYTES))
    window.dispatchEvent(new Event('pagehide'))
    expect(file.saves).toHaveLength(1)
    await arrive()
    expect(doc.status).toBe('saved')
  })

  it('a phone going to the background saves first, then locks', async () => {
    const scope = effectScope()
    scope.run(() => startLockWatch())
    session.signedIn = true
    setTouchPrimary(true)
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    setVisibility('hidden')
    expect(lockState.locked).toBe(true)
    const order = calls.map((c) => `${c.method} ${c.path}`)
    expect(order.indexOf('PUT /api/files/edit')).toBeGreaterThan(0)
    expect(order.indexOf('PUT /api/files/edit')).toBeLessThan(order.indexOf('POST /api/lock'))
    expect(inits().map((i) => i.keepalive)).toEqual([true])
    await arrive()
    expect(file.saves).toHaveLength(1)
    expect(doc.status).toBe('saved')
    scope.stop()
  })

  it('Lock now saves first too, and nothing is saved once locked', async () => {
    session.signedIn = true
    const file = fakeFile(PATH, 'ab')
    const doc = await opened()
    typeAtEnd(doc, 'c')
    lockNow()
    expect(file.saves).toHaveLength(1)
    await arrive()
    typeAtEnd(doc, 'd')
    await pause()
    expect(file.saves).toHaveLength(1)
  })
})
