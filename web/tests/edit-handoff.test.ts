// A file being edited handed to another window (PRD-42): its editing state taken out of one, made
// again in the other, and the words kept in the browser all the while.
import { undo, undoDepth } from '@codemirror/commands'
import { ChangeSet, Text } from '@codemirror/state'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import type { EditDoc } from '../src/files/edit/edits'
import type { HeldEdit, PackedEdit } from '../src/files/edit/handoff'
import { type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import {
  arrive,
  closeWindows,
  fakeBrowser,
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

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
})
afterEach(() => {
  closeWindows()
  vi.restoreAllMocks()
})

type Handing = Win & typeof import('../src/files/edit/handoff')

/** A window, with its own `handoff.ts`: the modules imported now are those of the newest one. */
async function windowWith(paths: string[], machines: MachineView[] = []): Promise<Handing> {
  const w = await openWindow(...paths)
  const handoff = await import('../src/files/edit/handoff')
  if (machines.length > 0) w.machine(machines)
  await w.start()
  return { ...w, ...handoff }
}

/** Takes the tab of the file out of `w`, as `packTab` does. */
async function takeOut(w: Handing, m = 'local'): Promise<{ held: HeldEdit; packed: PackedEdit | null }> {
  const held = w.holdEdit(m, PATH)
  w.setTabs([])
  await arrive()
  return { held, packed: JSON.parse(JSON.stringify(held.pack())) as PackedEdit | null }
}

function putIn(w: Handing, packed: PackedEdit, m = 'local'): EditDoc {
  const doc = w.restorePacked(m, PATH, packed)
  w.setTabs([m === 'local' ? PATH : `${m} ${PATH}`])
  return doc
}

/** The file moved from `one` to a new window, `during` run while neither has its tab. */
async function moved(one: Handing, during?: () => Promise<void> | void) {
  const two = await windowWith([])
  const { held, packed } = await takeOut(one)
  await during?.()
  const doc = putIn(two, packed!)
  held.forget()
  return { two, doc, packed: packed! }
}

const undoIn = (doc: EditDoc) =>
  undo({ state: doc.state!, dispatch: (tr) => doc.update(tr.state, tr.changes) })
const wordsOf = (row: Row) =>
  ChangeSet.fromJSON(row.changes).apply(Text.of(row.base!.split('\n'))).toString()
const words = async () => [...(await kept()).values()].map(wordsOf)
const idOf = (w: Win) => w.storage()['alweice-window']
const recordOf = (w: Win) => `${idOf(w)} local ${PATH}`

async function opened(text = 'ab', over: Partial<FakeFile> = {}) {
  const file = fakeFile(PATH, text, over)
  const one = await windowWith([PATH])
  return { file, one, doc: await one.opened() }
}

describe('in the other window', () => {
  it('what is not saved goes on, and is saved', async () => {
    const { file, one, doc } = await opened('ab\n', { encoding: 'big5', eol: 'crlf', bom: true })
    typeAtEnd(doc, 'c')
    const { hash } = file
    const { doc: there, packed } = await moved(one)
    expect(there.text()).toBe('ab\nc')
    expect(there).toMatchObject({ phase: 'ready', encoding: 'big5', eol: 'crlf', status: 'saving' })
    expect(packed.draft).toMatchObject({ baseHash: hash, bom: true, sent: null })
    await wait(1000)
    expect(file.text).toBe('ab\nc')
    expect(file.saves).toHaveLength(1)
    expect(file.saves[0]).toMatchObject({ base: hash, encoding: 'big5', eol: 'crlf' })
    expect(there).toMatchObject({ status: 'saved', notice: null })
    await wait(500)
    expect([...(await kept())]).toEqual([])
  })

  it('saved words can still be undone, and that is saved', async () => {
    const { file, one, doc } = await opened()
    typeAtEnd(doc, 'c')
    await wait(1000)
    const { doc: there } = await moved(one)
    await arrive()
    expect(there).toMatchObject({ status: 'saved', notice: null })
    expect(undoIn(there)).toBe(true)
    expect(there.text()).toBe('ab')
    await wait(1000)
    expect(file.text).toBe('ab')
    expect(there.status).toBe('saved')
  })

  it('nothing typed: nothing is said to be saved, and nothing is kept', async () => {
    const { one } = await opened()
    const { doc, packed } = await moved(one)
    expect(packed.touched).toBe(false)
    expect(doc.status).toBeNull()
    await wait(1000)
    expect(doc).toMatchObject({ status: null, notice: null, stuck: false })
    expect(doc.text()).toBe('ab')
    expect([...(await kept())]).toEqual([])
  })

  for (const arrived of [true, false]) {
    it(`a save on its way that ${arrived ? 'arrived' : 'did not arrive'}`, async () => {
      const { file, one, doc } = await opened()
      const answerSaves = file.holdSaves()
      if (!arrived) file.loseSaves('unwritten')
      typeAtEnd(doc, 'c')
      await wait(1000)
      expect(file.saves).toHaveLength(1)
      const { doc: there, packed } = await moved(one, async () => {
        answerSaves()
        await arrive()
        file.loseSaves(null)
      })
      expect(packed.draft.sent).not.toBeNull()
      await wait(1000)
      expect(there).toMatchObject({ status: 'saved', notice: null })
      expect(file.text).toBe('abc')
      expect(file.saves).toHaveLength(arrived ? 1 : 2)
    })
  }

  it('changed on the disk meanwhile: that shows, and nothing before it can be undone to', async () => {
    const { file, one, doc } = await opened()
    typeAtEnd(doc, 'c')
    await wait(1000)
    const { doc: there } = await moved(one, () => file.set('theirs'))
    await arrive()
    expect(there.text()).toBe('theirs')
    expect(there.notice).toBeNull()
    expect(undoDepth(there.state!)).toBe(0)
  })

  it('a Hub that cannot edit by then: the words are kept until it can', async () => {
    const file = fakeFile(PATH, 'ab', {}, 'm1')
    const one = await windowWith([`m1 ${PATH}`], [box()])
    typeAtEnd(await one.opened(PATH, 'm1'), 'c')
    const two = await windowWith([], [box({ features: ['files'] })])
    const { held, packed } = await takeOut(one, 'm1')
    const doc = putIn(two, packed!, 'm1')
    held.forget()
    await wait(1000)
    expect(doc).toMatchObject({ readonly: 'outdated', stuck: true })
    expect(await words()).toEqual(['abc'])
    two.machine([box()])
    await wait(1500)
    expect(doc.text()).toBe('abc')
    expect(file.text).toBe('abc')
  })

  it('a file open there already stays as it is', async () => {
    const { one, doc } = await opened()
    typeAtEnd(doc, 'c')
    const two = await windowWith([PATH])
    const there = await two.opened()
    const { packed } = await takeOut(one)
    expect(two.restorePacked('local', PATH, packed!)).toBe(there)
    expect(there.text()).toBe('ab')
  })
})

describe('without a text to hand over', () => {
  const MIB = 1024 * 1024
  const cases: [string, (f: FakeFile) => void][] = [
    ['being opened', (f) => void f.holdReads()],
    ['unreadable', (f) => f.failReads('FILE_UNREADABLE')],
    ['too big', (f) => f.set('x'.repeat(10 * MIB + 1))],
    ['not text', (f) => f.set('\0')],
  ]
  for (const [name, make] of cases) {
    it(name, async () => {
      const file = fakeFile(PATH, 'ab')
      make(file)
      const one = await windowWith([PATH])
      await one.opened()
      expect((await takeOut(one)).packed).toBeNull()
    })
  }

  it('its Hub cannot edit', async () => {
    fakeFile(PATH, 'ab', {}, 'm1')
    const one = await windowWith([`m1 ${PATH}`], [box({ features: ['files'] })])
    expect(await one.opened(PATH, 'm1')).toMatchObject({ readonly: 'outdated', stuck: false })
    expect((await takeOut(one, 'm1')).packed).toBeNull()
  })

  it('its Hub cannot edit any more, with words kept', async () => {
    const file = fakeFile(PATH, 'ab', {}, 'm1')
    file.failSaves('DISK_FULL', 507)
    const before = await windowWith([`m1 ${PATH}`], [box()])
    typeAtEnd(await before.opened(PATH, 'm1'), 'c')
    await wait(1000)
    const page = await before.reload(`m1 ${PATH}`)
    const one = { ...page, ...(await import('../src/files/edit/handoff')) }
    one.machine([box({ features: ['files'] })])
    await one.start()
    expect(await one.opened(PATH, 'm1')).toMatchObject({ readonly: 'outdated', stuck: true })
    expect((await takeOut(one, 'm1')).packed).toBeNull()
  })
})

describe('while neither window has it', () => {
  it('nothing is saved or watched, and nothing is forgotten', async () => {
    const { file, one, doc } = await opened()
    typeAtEnd(doc, 'c')
    const { held } = await takeOut(one)
    calls.length = 0
    // Leaving the page, and the editor going, both save what is not saved.
    window.dispatchEvent(new Event('pagehide'))
    expect(await doc.flush()).toBe(false)
    one.lockState.locked = true
    await arrive()
    one.lockState.locked = false
    await wait(40_000)
    expect(calls.filter((c) => c.path.startsWith('/api/files/'))).toEqual([])
    expect(file.text).toBe('ab')
    expect(await words()).toEqual(['abc'])
    expect(one.editOf('local', PATH)).toBe(doc)
    held.keep()
  })

  it('a save the core counted differently is not sent again', async () => {
    const { file, one, doc } = await opened()
    const answerSaves = file.holdSaves()
    file.failSaves('CHECK_FAILED', 409)
    typeAtEnd(doc, 'c')
    await wait(1000)
    const { held } = await takeOut(one)
    answerSaves()
    await arrive()
    expect(file.saves).toHaveLength(1)
    file.failSaves(null)
    held.keep()
    one.setTabs([PATH])
    await wait(1000)
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject({ status: 'saved', notice: null })
  })

  it('saved after all: its record stays until that is settled', async () => {
    const { file, one, doc } = await opened()
    const answerSaves = file.holdSaves()
    typeAtEnd(doc, 'c')
    await wait(1000)
    const { held } = await takeOut(one)
    answerSaves()
    await arrive()
    expect(file.text).toBe('abc')
    expect(await words()).toEqual(['abc'])
    held.keep()
    one.setTabs([PATH])
    await arrive()
    expect(doc.status).toBe('saved')
    expect(await words()).toEqual([])
  })
})

describe('put back', () => {
  it('goes on as it was, and is saved', async () => {
    const { file, one, doc } = await opened()
    const answerSaves = file.holdSaves()
    typeAtEnd(doc, 'c')
    const before = doc.state
    const { held } = await takeOut(one)
    held.keep()
    one.setTabs([PATH])
    expect(one.editOf('local', PATH)).toBe(doc)
    expect(doc.state).toBe(before)
    await arrive()
    expect([...(await kept()).keys()]).toEqual([recordOf(one)])
    answerSaves()
    await wait(1000)
    expect(file.text).toBe('abc')
    expect(doc.status).toBe('saved')
    expect([...(await kept())]).toEqual([])
  })

  it('hears of what changed meanwhile, and later', async () => {
    const { file, one, doc } = await opened()
    const { held } = await takeOut(one)
    file.set('one')
    held.keep()
    one.setTabs([PATH])
    await arrive()
    expect(doc.text()).toBe('one')
    file.set('two')
    await one.heard()
    expect(doc.text()).toBe('two')
  })
})

describe('the words kept in the browser', () => {
  it('are the other window\'s before they are gone from this one', async () => {
    const { file, one, doc } = await opened()
    file.failSaves('DISK_FULL', 507)
    const two = await windowWith([])
    const seen: number[] = []
    const count = async () => seen.push((await kept()).size)
    typeAtEnd(doc, 'c')
    const held = one.holdEdit('local', PATH)
    await count()
    one.setTabs([])
    await count()
    const packed = held.pack()!
    putIn(two, packed)
    // No pause in between: what it writes is on its way already.
    held.forget()
    await count()
    await arrive()
    await count()
    expect(Math.min(...seen)).toBeGreaterThanOrEqual(1)
    expect([...(await kept()).keys()]).toEqual([recordOf(two)])
    expect(await words()).toEqual(['abc'])
  })

  it('a long file is kept whole at once', async () => {
    const text = 'x'.repeat(1024 * 1024 + 1)
    const { file, one, doc } = await opened(text)
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'y')
    await moved(one)
    await arrive()
    expect((await words())[0]).toHaveLength(text.length + 1)
  })

  it('copied from a closed window: that one\'s go too once the other window settled them', async () => {
    const { file, one, doc } = await opened()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await wait(1000)
    one.close()
    const two = await windowWith([PATH])
    await two.opened()
    await wait(200)
    const { two: three, doc: there } = await moved(two)
    await wait(300)
    there.discard()
    await wait(500)
    three.close()
    two.close()
    const four = await windowWith([PATH])
    const again = await four.opened()
    await wait(500)
    expect(again).toMatchObject({ status: null, notice: null })
    expect(again.text()).toBe('ab')
    expect([...(await kept())]).toEqual([])
  })

  it('the page closed meanwhile: another window finds them', async () => {
    const { file, one, doc } = await opened()
    file.failSaves('DISK_FULL', 507)
    typeAtEnd(doc, 'c')
    await takeOut(one)
    window.dispatchEvent(new Event('pagehide'))
    one.close()
    const two = await windowWith([PATH])
    const there = await two.opened()
    await wait(200)
    expect(there.text()).toBe('abc')
  })

  it('opened here again meanwhile: what was typed since stays', async () => {
    const { file, one, doc } = await opened()
    typeAtEnd(doc, 'c')
    const { held } = await takeOut(one)
    one.setTabs([PATH])
    await arrive()
    typeAtEnd(doc, 'd')
    held.forget()
    await arrive()
    expect(one.editOf('local', PATH)).toBe(doc)
    expect(doc.text()).toBe('abcd')
    await wait(1000)
    expect(file.text).toBe('abcd')
    expect([...(await kept())]).toEqual([])
  })
})
