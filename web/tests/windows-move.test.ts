// A tab that goes from one Hub window to another (PRD-42 I5): what each of the two does, what goes
// with the tab, and what is made of a window that does not answer.
import { undo } from '@codemirror/commands'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetKeepalive } from '../src/files/edit/api'
import type { PartBox } from '../src/workspace/parts'
import type { Tab, Target } from '../src/workspace/tabs'
import { fakeFile, typeAtEnd } from './edit-helpers'
import { fakeBrowser, kept } from './edit-windows-helpers'
import { answer, FakeBroadcastChannel, state, useFakeCore } from './harness'
import {
  arrive as arriveOnce,
  blanks,
  conversation,
  fakeWindows,
  file,
  forgetWindows,
  type Opening,
  openWindow,
  shared,
  wait as waitOnce,
  type Win,
} from './windows-helpers'

useFakeCore()

beforeEach(() => {
  fakeBrowser()
  fakeWindows()
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
  answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
})
afterEach(() => {
  forgetWindows()
  vi.restoreAllMocks()
})

/** Also what IndexedDB does. */
async function arrive() {
  for (let i = 0; i < 3; i++) await arriveOnce()
}
async function wait(ms: number) {
  await waitOnce(ms)
  await arrive()
}

const G = 'a'.repeat(32)
const ID = 'b'.repeat(32)
const PATH = '/w/a.txt'
const TXT = file(PATH)
const S = (n: number) => conversation(`S${n}`)

const moves = true
const openMain = (more: Opening = {}) => openWindow({ name: `alweice.${G}.main`, moves, ...more })
const openDetached = (more: Opening = {}) =>
  openWindow({ name: `alweice.${G}.${ID}`, moves, ...more })

/** Puts the tabs in the window, each on the right of the one before. */
async function show(w: Win, ...tabs: Tab[]) {
  for (const t of tabs) await w.go(() => w.insertTab(t, null))
  await arrive()
}
/** What `tabs` of the parts of `w` are, its current ones marked. */
const partsOf = (w: Win) =>
  w.parts.value.map((p) =>
    p.tabs.map((t) => (t.kind === 'file' ? t.path : t.id) + (t === p.active ? '*' : '')).join(' '),
  )
const closed = (w: Win) => w.ctx.close.mock.calls.length > 0

/** The window the browser opened last loads the Hub. */
async function loadNew(from: Win, more: Opening = {}, settle = true): Promise<Win> {
  const w = await openWindow(
    { name: blanks.at(-1)!.name, opener: from.ref, moves, ...more },
    settle,
  )
  await arrive()
  return w
}
/** Moves the tab of `w` to a new window. */
async function moveOut(w: Win, tab: Tab, more: Opening = {}): Promise<Win> {
  expect(w.run(() => w.moveToNewWindow(w.tabKey(tab)))).toBe(true)
  return loadNew(w, more)
}
const ask = (w: Win, from: string, tab: Tab, to: Target | null = null, nonce = 'n1') =>
  w.go(() => w.askFor({ from, key: w.tabKey(tab), to, nonce }))

/** A window only the test speaks for: what it hears, and `say`. */
function other(group = G) {
  const heard: Record<string, unknown>[] = []
  const channel = new FakeBroadcastChannel('alweice-windows')
  channel.onmessage = (e) => heard.push(e.data as Record<string, unknown>)
  return {
    of: (type: string) => heard.filter((m) => m.type === type),
    async say(type: string, fields: object) {
      channel.postMessage({ v: 1, type, group, ...fields })
      await arrive()
    },
  }
}

describe('to a new window', () => {
  it('a conversation: it is there only, and here its neighbour is the current one (V7)', async () => {
    const main = await openMain()
    await show(main, S(1), S(2), S(3))
    await main.go(() => main.showTab(main.tabKey(S(2))))
    const one = await moveOut(main, S(2))
    expect(partsOf(one)).toEqual(['S2*'])
    expect(partsOf(main)).toEqual(['S1 S3*'])
    expect(one.record.want).toBeUndefined()
    await wait(10_000)
    expect(partsOf(main)).toEqual(['S1 S3*'])
    expect(closed(one)).toBe(false)
  })

  it('a part left empty goes (V7)', async () => {
    const main = await openMain()
    await show(main, S(1))
    await main.go(() =>
      main.insertTab(S(2), { part: main.currentPart.value, side: 'right' }),
    )
    expect(partsOf(main)).toEqual(['S1*', 'S2*'])
    await moveOut(main, S(2))
    expect(partsOf(main)).toEqual(['S1*'])
  })

  it('a file: its words, what can be undone, its place and Edit go along (V7)', async () => {
    const f = fakeFile('/w/a.md', 'ab')
    f.failSaves('DISK_FULL', 507)
    const MD: Tab = { kind: 'file', machine: 'local', path: '/w/a.md', mode: 'edit' }
    const main = await openMain()
    await show(main, S(1), MD)
    const doc = main.run(() => main.openEdit('local', '/w/a.md'))
    await arrive()
    main.run(() => typeAtEnd(doc, 'WORDS'))
    await wait(1000)
    main.fileTabEntry('local', '/w/a.md').scroll = { line: 7, offset: 3 }

    const one = await moveOut(main, MD)
    expect(main.shown).toEqual(['S1'])
    expect(main.editOf('local', '/w/a.md')).toBeNull()
    expect(one.tabs.value).toEqual([MD])
    expect(one.fileTabEntry('local', '/w/a.md').scroll).toEqual({ line: 7, offset: 3 })
    const there = one.editOf('local', '/w/a.md')!
    expect(there.text()).toBe('abWORDS')
    // One record, of the window that has it now.
    await wait(500)
    expect([...(await kept()).keys()]).toEqual([`${one.storage['alweice-window']} local /w/a.md`])
    one.run(() =>
      undo({ state: there.state!, dispatch: (tr) => there.update(tr.state, tr.changes) }),
    )
    expect(there.text()).toBe('ab')
  })

  it('blocked: it stays, and nothing is left of the window (V4)', async () => {
    const main = await openMain()
    await show(main, S(1))
    main.ctx.open.mockImplementation(() => null)
    expect(main.run(() => main.moveToNewWindow(main.tabKey(S(1))))).toBe(false)
    expect(main.shown).toEqual(['S1'])
    expect([...main.run(() => main.groupRecords()).keys()]).toEqual(['main'])
  })

  it('asked for twice: only one window opens, until that one may be taken for lost', async () => {
    const main = await openMain()
    await show(main, S(1))
    const move = () => main.run(() => main.moveToNewWindow(main.tabKey(S(1))))
    expect([move(), move()]).toEqual([true, true])
    expect(blanks).toHaveLength(1)
    await wait(10_000)
    move()
    expect(blanks).toHaveLength(2)
  })

  it('asks once it is signed in and unlocked (V15)', async () => {
    const main = await openMain()
    await show(main, S(1), S(2))
    main.run(() => main.moveToNewWindow(main.tabKey(S(1))))
    const heard = other()
    const one = await loadNew(main, { locked: true })
    expect(heard.of('want')).toEqual([])
    expect(one.record.want).toBeDefined()
    expect(closed(one)).toBe(false)
    await one.go(() => (one.lockState.locked = false))
    await arrive()
    expect(heard.of('want')).toHaveLength(1)
    expect(one.shown).toEqual(['S1'])
    expect(one.record.want).toBeUndefined()
  })

  it('loaded again before the tab arrived, it asks again (V15)', async () => {
    const f = fakeFile(PATH, 'ab')
    f.failSaves('DISK_FULL', 507)
    const main = await openMain()
    await show(main, S(1), TXT)
    const doc = main.run(() => main.openEdit('local', PATH))
    await arrive()
    main.run(() => typeAtEnd(doc, 'WORDS'))
    await wait(1000)
    main.run(() => main.moveToNewWindow(main.tabKey(TXT)))
    const id = blanks[0]!.name.split('.')[2]!
    const { want } = main.run(() => main.readRecord(id))!
    // It asked, and its page was gone before it could take the answer.
    const gone = other()
    await gone.say('want', { to: 'main', from: id, key: want!.key, nonce: want!.nonce })
    expect(gone.of('pack')).toHaveLength(1)
    expect(main.shown).toEqual(['S1'])
    const one = await loadNew(main)
    expect(gone.of('pack')).toHaveLength(2)
    expect(one.shown).toEqual([PATH])
    expect(one.editOf('local', PATH)!.text()).toBe('abWORDS')
    await wait(6000)
    expect(main.shown).toEqual(['S1'])
  })

  it('signed out, it closes (V15)', async () => {
    const main = await openMain()
    await show(main, S(1))
    main.run(() => main.moveToNewWindow(main.tabKey(S(1))))
    const one = await loadNew(main, { signedIn: false })
    expect(closed(one)).toBe(true)
  })
})

describe('into a window that is open', () => {
  it('at the place asked for; a detached one left without tabs closes (V7)', async () => {
    const main = await openMain()
    await show(main, S(1))
    const one = await openDetached({ path: '/sessions/S2' })
    const part = main.currentPart.value
    await ask(main, ID, S(2), { part, side: 'left' })
    await arrive()
    expect(partsOf(main)).toEqual(['S1*', 'S2*'])
    const { root } = main.layout.value
    expect(root.kind === 'split' && (root.items[0] as PartBox).tabs).toEqual([S(2)])
    expect(one.shown).toEqual([])
    expect(closed(one)).toBe(true)
  })

  it('it waits for the answer before it closes, also without tabs', async () => {
    const one = await openDetached({ path: '/sessions/S2' })
    const dest = other()
    await dest.say('want', { to: ID, from: 'main', key: one.tabKey(S(2)), nonce: 'n1' })
    expect(one.shown).toEqual([])
    await wait(4000)
    expect(closed(one)).toBe(false)
    await dest.say('got', { to: ID, nonce: 'n1' })
    expect(closed(one)).toBe(true)
  })
})

describe('to the main window (V17)', () => {
  it('it comes to the front, and has the tab on the right of its current one', async () => {
    const main = await openMain()
    await show(main, S(1), S(2))
    await main.go(() => main.showTab(main.tabKey(S(1))))
    const one = await openDetached({ path: '/sessions/S3', opener: main.ref })
    await show(one, S(4))
    void one.run(() => one.moveToMain(one.tabKey(S(3))))
    await arrive()
    expect(main.ref.focus).toHaveBeenCalledTimes(1)
    expect(partsOf(main)).toEqual(['S1 S3* S2'])
    expect(partsOf(one)).toEqual(['S4*'])
  })

  it('one that is locked does not ask for it', async () => {
    const main = await openMain()
    const one = await openDetached({ path: '/sessions/S3', opener: main.ref })
    await main.go(() => (main.lockState.locked = true))
    const heard = other()
    void one.run(() => one.moveToMain(one.tabKey(S(3))))
    await arrive()
    expect(heard.of('take')).toHaveLength(1)
    expect(heard.of('want')).toEqual([])
    expect(one.shown).toEqual(['S3'])
  })

  it('what does not say whose tab it is changes nothing', async () => {
    await openMain()
    const from = other()
    for (const more of [{ from: 1, key: 'k' }, { from: ID }]) {
      await from.say('take', { to: 'main', ...more })
    }
    expect(from.of('want')).toEqual([])
  })
})

describe('the other window has no such tab (V8)', () => {
  it('a new window opens it as any other', async () => {
    const main = await openMain()
    await show(main, S(1), S(2))
    main.run(() => main.moveToNewWindow(main.tabKey(S(1))))
    await main.go(() => void main.takeTab(main.tabKey(S(1))))
    const one = await loadNew(main)
    expect(one.shown).toEqual(['S1'])
    expect(one.record.want).toBeUndefined()
  })

  it('unless a third window has it by now', async () => {
    const main = await openMain()
    await show(main, S(1), S(2))
    main.run(() => main.moveToNewWindow(main.tabKey(S(1))))
    const third = await openDetached({ path: '/sessions/S3', opener: main.ref })
    await ask(third, 'main', S(1))
    await arrive()
    expect(third.shown).toEqual(['S3', 'S1'])
    const one = await loadNew(main)
    await wait(200)
    expect(one.shown).toEqual([])
    expect(closed(one)).toBe(true)
  })

  it('one that asked for it changes nothing', async () => {
    const main = await openMain()
    const one = await openDetached({ path: '/sessions/S2' })
    const before = main.layout.value
    await ask(main, ID, S(9))
    await wait(6000)
    expect(main.layout.value).toBe(before)
    expect(one.shown).toEqual(['S2'])
  })
})

describe('no answer', () => {
  it('to one that asked: after 5 seconds nothing has changed (V9)', async () => {
    const main = await openMain()
    await show(main, S(1))
    const before = main.layout.value
    await ask(main, ID, S(2))
    await wait(5000)
    const late = other()
    await late.say('pack', { to: 'main', nonce: 'n1', pack: { v: 1, tab: S(2) } })
    expect(main.layout.value).toBe(before)
    expect(late.of('got')).toEqual([])
  })

  it('to a new window: it opens the tab, with the words the browser kept (V9)', async () => {
    const f = fakeFile(PATH, 'ab')
    f.failSaves('DISK_FULL', 507)
    const main = await openMain()
    const from = await openDetached({ path: '/sessions/S2', opener: main.ref })
    await show(from, TXT)
    const doc = from.run(() => from.openEdit('local', PATH))
    await arrive()
    from.run(() => typeAtEnd(doc, 'WORDS'))
    await wait(1000)
    from.run(() => from.moveToNewWindow(from.tabKey(TXT)))
    await from.close()
    const one = await loadNew(main)
    await wait(4000)
    expect(one.shown).toEqual([])
    expect(closed(one)).toBe(false)
    await wait(1000)
    expect(one.shown).toEqual([PATH])
    const there = one.run(() => one.openEdit('local', PATH))
    // Read from the database first, then the other windows are asked.
    await arrive()
    await wait(300)
    expect(there.text()).toBe('abWORDS')
  })

  it('that it arrived: after 5 seconds the tab is back where it was (V10)', async () => {
    const main = await openMain()
    await show(main, S(1), S(2))
    await main.go(() => main.insertTab(S(3), { part: main.currentPart.value, side: 'right' }))
    const before = structuredClone(main.layout.value)
    const dest = other()
    await dest.say('want', { to: 'main', from: ID, key: main.tabKey(S(3)), nonce: 'n1' })
    expect(dest.of('pack')).toHaveLength(1)
    expect(partsOf(main)).toEqual(['S1 S2*'])
    await wait(4900)
    expect(partsOf(main)).toEqual(['S1 S2*'])
    await wait(100)
    expect(main.layout.value).toEqual(before)
  })

  it('from one that is locked, which says nothing (V14)', async () => {
    const main = await openMain()
    await show(main, S(1), S(2))
    const heard = other()
    main.run(() => main.moveToNewWindow(main.tabKey(S(1))))
    await main.go(() => (main.lockState.locked = true))
    const one = await loadNew(main)
    await wait(4000)
    expect(one.shown).toEqual([])
    await wait(1000)
    expect(one.shown).toEqual(['S1'])
    expect(heard.of('pack')).toEqual([])
    expect(main.shown).toEqual(['S1', 'S2'])
  })
})

describe('what comes twice, or late', () => {
  it('a pack: it is taken once, and answered each time (V11)', async () => {
    const main = await openMain()
    const from = other()
    await ask(main, ID, S(2))
    const pack = { to: 'main', nonce: 'n1', pack: { v: 1, tab: S(2) } }
    await from.say('pack', pack)
    await main.go(() => void main.takeTab(main.tabKey(S(2))))
    await from.say('pack', pack)
    expect(main.shown).toEqual([])
    expect(from.of('got')).toMatchObject([
      { to: ID, nonce: 'n1' },
      { to: ID, nonce: 'n1' },
    ])
  })

  /** `main` gave the file away, heard nothing for 5 seconds, and has it back. */
  async function putBack() {
    const f = fakeFile(PATH, 'ab')
    f.failSaves('DISK_FULL', 507)
    const main = await openMain()
    await show(main, S(1), TXT)
    const doc = main.run(() => main.openEdit('local', PATH))
    await arrive()
    main.run(() => typeAtEnd(doc, 'WORDS'))
    await wait(1000)
    const one = await openDetached({ path: '/sessions/S2', opener: main.ref })
    const dest = other()
    await dest.say('want', { to: 'main', from: ID, key: main.tabKey(TXT), nonce: 'n1' })
    const [{ pack }] = dest.of('pack') as [{ pack: never }]
    await wait(5000)
    expect(main.shown).toEqual(['S1', PATH])
    one.run(() => {
      one.restoreEdit('local', PATH, (pack as { edit: { draft: never } }).edit.draft)
      one.insertTab(TXT, null)
    })
    await one.go(() => {})
    one.run(() => typeAtEnd(one.editOf('local', PATH)!, '2'))
    await wait(1000)
    return { main, one, dest, doc }
  }

  it('that it arrived, once it was put back: it goes, the words there stay (V12)', async () => {
    const { main, one, dest } = await putBack()
    await dest.say('got', { to: 'main', nonce: 'n1' })
    await wait(500)
    expect(main.shown).toEqual(['S1'])
    expect(one.shown).toEqual(['S2', PATH])
    expect([...(await kept()).keys()]).toEqual([`${one.storage['alweice-window']} local ${PATH}`])
    expect(one.editOf('local', PATH)!.text()).toBe('abWORDS2')
  })

  it('and words typed here since are not lost with it', async () => {
    const { main, dest, doc } = await putBack()
    main.run(() => typeAtEnd(doc, 'MORE'))
    await arrive()
    await dest.say('got', { to: 'main', nonce: 'n1' })
    expect(main.shown).toEqual(['S1', PATH])
    expect(doc.text()).toBe('abWORDSMORE')
  })
})

describe('a file that the other window has open, too', () => {
  async function both(words: string) {
    const f = fakeFile(PATH, 'ab')
    f.failSaves('DISK_FULL', 507)
    const main = await openMain()
    await show(main, S(1), TXT)
    main.run(() => main.openEdit('local', PATH))
    const one = await openDetached({ path: '/sessions/S2', opener: main.ref })
    await show(one, TXT)
    const doc = one.run(() => one.openEdit('local', PATH))
    await arrive()
    await wait(300)
    if (words) one.run(() => typeAtEnd(doc, words))
    await wait(1000)
    await ask(main, ID, TXT)
    await wait(5000)
    return { main, one }
  }

  it('unsaved words stay in the window that has them', async () => {
    const { main, one } = await both('WORDS')
    expect(one.shown).toEqual(['S2', PATH])
    expect(one.editOf('local', PATH)!.text()).toBe('abWORDS')
    expect(main.editOf('local', PATH)!.text()).toBe('ab')
    expect([...(await kept()).keys()]).toEqual([`${one.storage['alweice-window']} local ${PATH}`])
  })

  it('with nothing unsaved, one of the two is left', async () => {
    const { main, one } = await both('')
    expect(one.shown).toEqual(['S2'])
    expect(main.shown).toEqual(['S1', PATH])
  })
})

describe('what is no message for this window (V13)', () => {
  it('nothing is given away', async () => {
    const main = await openMain()
    await show(main, S(1))
    const key = main.tabKey(S(1))
    const good = { to: 'main', from: ID, key, nonce: 'n1' }
    const heard = other()
    for (const more of [{ from: 1 }, { key: null }, { nonce: {} }, { v: 2 }, { to: ID }, { group: ID }]) {
      await heard.say('want', { ...good, ...more })
    }
    expect(heard.of('pack')).toEqual([])
    expect(main.shown).toEqual(['S1'])
    await heard.say('want', good)
    expect(heard.of('pack')).toHaveLength(1)
    // Nor is this taken for the answer.
    for (const more of [{ nonce: 1 }, { nonce: 'n2' }, { v: 2 }, { group: ID }]) {
      await heard.say('got', { to: 'main', nonce: 'n1', ...more })
    }
    await wait(5000)
    expect(main.shown).toEqual(['S1'])
  })

  it('nothing is taken', async () => {
    const main = await openMain()
    await ask(main, ID, S(2))
    const from = other()
    const good = { to: 'main', nonce: 'n1', pack: { v: 1, tab: S(2) } }
    for (const more of [
      { nonce: 1 },
      { nonce: 'n2' },
      { v: 2 },
      { group: ID },
      { pack: undefined },
      { pack: { v: 2, tab: S(2) } },
      { pack: { v: 1, tab: { kind: 'other' } } },
      { pack: { v: 1, tab: TXT, edit: { draft: 'x' } } },
    ]) {
      await from.say('pack', { ...good, ...more })
    }
    expect(main.shown).toEqual([])
    expect(from.of('got')).toEqual([])
    await from.say('pack', good)
    expect(main.shown).toEqual(['S2'])
  })
})

it('one that locked while the tab was on its way has it once unlocked', async () => {
  const main = await openMain()
  const from = other()
  await ask(main, ID, S(2))
  await main.go(() => (main.lockState.locked = true))
  await from.say('pack', { to: 'main', nonce: 'n1', pack: { v: 1, tab: S(2) } })
  expect(from.of('got')).toHaveLength(1)
  await main.go(() => (main.lockState.locked = false))
  expect(main.shown).toEqual(['S2'])
  expect(shared.getItem(`alweice-hub-win.${G}.main`)).toContain('S2')
})
