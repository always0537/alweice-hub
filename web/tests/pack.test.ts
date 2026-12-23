// A tab taken out of the window as data and put in again (PRD-42), in the whole app: what it shows
// is there again. The other window is this one, after the data went through JSON.
import { undo, undoDepth } from '@codemirror/commands'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Session } from '../src/api'
import { peekConversation } from '../src/conversations'
import { resetKeepalive } from '../src/files/edit/api'
import { editOf } from '../src/files/edit/edits'
import { fileTabEntry, resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { resetSessions } from '../src/sessions'
import { packTab, type TabPack, unpackTab } from '../src/workspace/pack'
import {
  activeTab,
  currentPart,
  fileModeOf,
  layout,
  moveTab,
  openFile,
  openSession,
  parts,
  retargetFiles,
  setFileMode,
  showTab,
  type Tab,
  tabKey,
  tabs,
} from '../src/workspace/tabs'
import { fakeFile, typeAtEnd } from './edit-helpers'
import { viewOf } from './edit-view-helpers'
import { arrive, fakeBrowser, wait } from './edit-windows-helpers'
import { serve } from './file-tab-helpers'
import { answer, calls, open, router, sessionOf, state, useFakeCore, wrapper } from './harness'

useFakeCore()

const TXT = '/w/a.txt'
const MD = '/w/a.md'
const LINES = Array.from({ length: 200 }, (_, i) => `line ${i + 1}`).join('\n')

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  resetFileTabs()
  resetTextPrefs()
  localStorage.clear()
  let codes = 0
  answer('POST /api/files/link', ...Array.from({ length: 20 }, () => ({
    status: 200,
    body: { code: `c${++codes}` },
  })))
})
afterEach(() => {
  wrapper?.unmount()
  resetSessions()
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const session = (id: string): Tab => ({ kind: 'session', machine: 'local', id })
const file = (path: string): Tab => ({ kind: 'file', machine: 'local', path })
const keyOf = (id: string) => tabKey(id.startsWith('/') ? file(id) : session(id))
const nameOf = (t: Tab | null) => (t === null ? null : t.kind === 'session' ? t.id : t.path)
/** Each part's tabs, its current one marked, the current part in brackets. */
const shown = () =>
  parts.value.map((p) => {
    const names = p.tabs.map((t) => (t === p.active ? `${nameOf(t)}*` : nameOf(t))).join(' ')
    return p.id === currentPart.value ? `[${names}]` : names
  })
const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const element = (name: string) => wrapper.get(`[data-test=${name}]`).element as HTMLElement

const tool = (n: number) => ({
  type: 'tool',
  toolCallId: `c${n}`,
  title: `cargo test ${n}`,
  ok: true,
  kind: 'execute',
  target: 'cargo test',
  input: null,
  output: 'fine',
  diff: null,
  truncated: false,
})
const ITEMS = [{ type: 'user', text: 'one' }, tool(1), tool(2), { type: 'assistant', text: 'ok' }]

/** S1 to S4 on the list; what each holds is read, unless it is in `unread`. */
async function start(ids: string[], unread: string[] = []) {
  const sessions: Session[] = ['S1', 'S2', 'S3', 'S4'].map((id) => sessionOf(id, { state: 'running' }))
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) {
    const body = {
      items: ITEMS,
      unavailable: false,
      session: s,
      pending: [],
      queued: [],
      turnRunning: false,
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
    }
    answer(`GET /api/sessions/${s.id}/items`, unread.includes(s.id) ? 'pending' : { status: 200, body })
  }
  await open('/')
  await arrive()
  for (const id of ids) {
    if (id.startsWith('/')) openFile('local', id)
    else openSession('local', id)
    await arrive()
  }
}

/** Packs the tab; it goes to the other window, and what that window gets is given. */
async function sent(id: string): Promise<TabPack> {
  const packed = (await packTab(keyOf(id)))!
  const { pack } = packed
  // It can be sent as it is, in either way.
  expect(JSON.parse(JSON.stringify(pack))).toEqual(pack)
  expect(structuredClone(pack)).toEqual(pack)
  packed.forget()
  await arrive()
  return JSON.parse(JSON.stringify(pack)) as TabPack
}

describe('a conversation', () => {
  /** jsdom has no layout: the reader is `top` px down, and every turn starts 40 px above that. */
  async function scrolledUp() {
    const el = element('scroller')
    Object.defineProperty(el, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(el, 'clientHeight', { value: 500, configurable: true })
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.turnKey === undefined
        ? new DOMRect(0, 0, 100, 500)
        : new DOMRect(0, -40, 100, 900)
    })
    el.scrollTop = 40
    await byTest('scroller').trigger('scroll')
    await arrive()
  }

  for (const others of [['S2'], []]) {
    it(`comes back as it was left, ${others.length ? 'another taking its place' : 'the only tab'}`, async () => {
      await start([...others, 'S1'])
      await byTest('group-summary').trigger('click')
      await byTest('chat-input').setValue('not sent')
      await scrolledUp()
      const turn = element('items').querySelector<HTMLElement>('[data-turn-key]')!.dataset.turnKey
      const pack = await sent('S1')
      expect(pack).toEqual({
        v: 1,
        tab: session('S1'),
        conversation: {
          anchor: { block: turn, offset: -40 },
          openGroups: [expect.any(Number)],
          thinkingLater: [],
          runningTurnAtLeave: null,
        },
      })
      expect(tabs.value.map(nameOf)).toEqual(others)
      expect(router.currentRoute.value.path).toBe(others.length ? '/sessions/S2' : '/')

      peekConversation('S1')!.ui = null
      unpackTab(pack, null)
      await arrive()
      expect(nameOf(activeTab.value)).toBe('S1')
      expect(byTest('group-summary').attributes('aria-expanded')).toBe('true')
      expect((element('chat-input') as HTMLTextAreaElement).value).toBe('not sent')
    })
  }

  it('one this window never had: how it looked is known once it is opened', async () => {
    await start(['S1'])
    const ui = { anchor: null, openGroups: [1], thinkingLater: [], runningTurnAtLeave: null }
    expect(peekConversation('S9')).toBeNull()
    unpackTab({ v: 1, tab: session('S9'), conversation: ui }, null)
    const { openConversation } = await import('../src/conversations')
    expect(openConversation('S9').ui).toEqual(ui)
  })

  it('never read: there is nothing to say, and it shows as any other', async () => {
    await start(['S2', 'S1'], ['S1'])
    const pack = await sent('S1')
    expect(pack.conversation).toBeNull()
    unpackTab(pack, null)
    await arrive()
    expect(byTest('items-loading').exists()).toBe(true)
  })
})

describe('a file', () => {
  it('a text: its place, its line, its words and what can be undone', async () => {
    const f = fakeFile(TXT, LINES)
    await start(['S1'])
    openFile('local', TXT, 5)
    await arrive()
    const view = viewOf(wrapper)
    view.dispatch({ changes: { from: 0, insert: 'new ' }, userEvent: 'input.type' })
    // The line in the address was gone to; the reader went on from there.
    view.scrollDOM.scrollTop = 1000
    fileTabEntry('local', TXT).encoding = 'big5'
    const pack = await sent(TXT)
    expect(pack.tab).toEqual({ ...file(TXT), line: 5 })
    expect(pack.file).toEqual({
      scroll: { line: expect.any(Number), offset: expect.any(Number) },
      rendered: null,
      lineShown: 5,
      encoding: 'big5',
    })
    expect(pack.file!.scroll!.line).toBeGreaterThan(20)
    expect(editOf('local', TXT)).toBeNull()

    const scrolled = vi.spyOn(Object.getPrototypeOf(view), 'dispatch')
    unpackTab(pack, null)
    const { scroll, lineShown, encoding } = pack.file!
    expect(fileTabEntry('local', TXT)).toMatchObject({ scroll, lineShown, encoding })
    await arrive()
    const again = viewOf(wrapper)
    // Only back to its place: going to the line of the address would mark that line, too.
    const effects = scrolled.mock.calls.flatMap(([spec]) => (spec as { effects?: unknown }).effects ?? [])
    expect(effects).toHaveLength(1)
    expect(again.state.doc.line(1).text).toBe('new line 1')
    undo(again)
    expect(again.state.doc.line(1).text).toBe('line 1')
    await wait(1500)
    expect(f.text).toBe(LINES)
  })

  it('a Markdown file: where View was', async () => {
    fakeFile(MD, '# One\n\ntwo\n\nthree\n')
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      const { sourceLine } = this.dataset
      const top = this.closest('[data-test=markdown-scroll]')?.scrollTop ?? 0
      return new DOMRect(0, sourceLine ? (Number(sourceLine) - 1) * 50 - top : 0, 100, 40)
    })
    await start(['S1', MD])
    element('markdown-scroll').scrollTop = 110
    const pack = await sent(MD)
    expect(pack.file!.rendered).toEqual({ line: 3, offset: 10 })
    unpackTab(pack, null)
    await arrive()
    expect(element('markdown-scroll').scrollTop).toBe(110)
  })

  it('a Markdown file too big to edit: where View was', async () => {
    const f = fakeFile(MD, 'x')
    f.set(`# One\n\ntwo\n\nthree\n${' '.repeat(10 * 1024 * 1024)}`)
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      const { sourceLine } = this.dataset
      const top = this.closest('[data-test=markdown-scroll]')?.scrollTop ?? 0
      return new DOMRect(0, sourceLine ? (Number(sourceLine) - 1) * 50 - top : 0, 100, 40)
    })
    await start(['S1', MD])
    element('markdown-scroll').scrollTop = 110
    const pack = await sent(MD)
    expect(pack.file!.rendered).toEqual({ line: 3, offset: 10 })
    unpackTab(pack, null)
    await arrive()
    expect(element('markdown-scroll').scrollTop).toBe(110)
  })

  it('one that cannot be read completely stays read-only', async () => {
    fakeFile(TXT, 'ab', { readable: false })
    await start(['S1', TXT])
    expect(editOf('local', TXT)!.readonly).toBe('unreadable')
    unpackTab(await sent(TXT), null)
    await arrive()
    expect(editOf('local', TXT)).toMatchObject({ readonly: 'unreadable', status: null })
  })

  it('a Markdown file in Edit stays in Edit', async () => {
    fakeFile(MD, '# One\n')
    await start(['S1', MD])
    setFileMode('local', MD, 'edit')
    await arrive()
    const pack = await sent(MD)
    expect(pack.tab).toEqual({ ...file(MD), mode: 'edit' })
    unpackTab(pack, null)
    await arrive()
    expect(fileModeOf('local', MD)).toBe('edit')
    expect(byTest('text-editor').exists()).toBe(true)
  })

  it('one that is no text has nothing to edit, and opens as any other', async () => {
    serve('/w/a.bin', [0, 1, 2], { kind: 'binary' })
    await start(['S1', '/w/a.bin'])
    const pack = await sent('/w/a.bin')
    expect(pack.edit).toBeNull()
    const reads = calls.length
    unpackTab(pack, null)
    await arrive()
    expect(calls.length).toBeGreaterThan(reads)
    expect(byTest('file-tab').exists()).toBe(true)
    expect(byTest('text-editor').exists()).toBe(false)
  })

  it('one too big to edit comes back to its place', async () => {
    const f = fakeFile(TXT, 'x')
    f.set(`${'y'.repeat(99)}\n`.repeat(110_000))
    await start(['S1', TXT])
    expect(editOf('local', TXT)!.phase).toBe('too-big')
    const pack = await sent(TXT)
    expect(pack.edit).toBeNull()
    pack.file!.scroll = { line: 7, offset: 3 }
    unpackTab(pack, null)
    await arrive()
    expect(byTest('text-viewer').exists()).toBe(true)
    const entry = fileTabEntry('local', TXT)
    expect(entry.scroll).toEqual({ line: 7, offset: 3 })
  })
})

describe('packing', () => {
  it('no such tab: nothing changes', async () => {
    await start(['S1'])
    const before = layout.value
    expect(await packTab(keyOf('S2'))).toBeNull()
    expect(layout.value).toBe(before)
  })

  it('twice: only the first one has it, until that is settled', async () => {
    fakeFile(TXT, 'ab')
    await start(['S1', TXT])
    const first = packTab(keyOf(TXT))
    expect(await packTab(keyOf(TXT))).toBeNull()
    const packed = (await first)!
    openFile('local', TXT)
    await arrive()
    expect(await packTab(keyOf(TXT))).toBeNull()
    expect(tabs.value.map(nameOf)).toEqual(['S1', TXT])
    packed.keep()
    packed.forget()
    await arrive()
    expect(editOf('local', TXT)!.text()).toBe('ab')
    const again = await packTab(keyOf(TXT))
    expect(again).not.toBeNull()
    again!.forget()
  })
})

describe('put back', () => {
  /** `S1 S2*` on the left, S3 alone on the right, which is the current part. */
  async function split() {
    await start(['S1', 'S2', 'S3'])
    moveTab(keyOf('S3'), { part: currentPart.value, side: 'right' })
    await arrive()
    expect(shown()).toEqual(['S1 S2*', '[S3*]'])
  }

  for (const [id, left] of [
    ['S3', ['[S1 S2*]']],
    ['S1', ['S2*', '[S3*]']],
    ['S2', ['S1*', '[S3*]']],
  ] as const) {
    it(`${id}: all is as it was before`, async () => {
      await split()
      const before = structuredClone(layout.value)
      const { fullPath } = router.currentRoute.value
      const packed = (await packTab(keyOf(id)))!
      await arrive()
      expect(shown()).toEqual(left)
      packed.keep()
      await arrive()
      expect(layout.value).toEqual(before)
      expect(router.currentRoute.value.fullPath).toBe(fullPath)
    })
  }

  it('the only tab: the address is back, too', async () => {
    await start(['S1'])
    const packed = (await packTab(keyOf('S1')))!
    await arrive()
    expect(router.currentRoute.value.path).toBe('/')
    packed.keep()
    await arrive()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(byTest('items').exists()).toBe(true)
  })

  it('what changed meanwhile stays: it goes to the current part', async () => {
    await split()
    const packed = (await packTab(keyOf('S3')))!
    moveTab(keyOf('S1'), { part: currentPart.value, side: 'left' })
    await arrive()
    expect(shown()).toEqual(['S2*', '[S1*]'])
    packed.keep()
    await arrive()
    expect(shown()).toEqual(['S2*', '[S1 S3*]'])
  })

  it('a file keeps its place', async () => {
    fakeFile(TXT, LINES)
    await start(['S1', TXT])
    const entry = fileTabEntry('local', TXT)
    viewOf(wrapper).scrollDOM.scrollTop = 1000
    const packed = (await packTab(keyOf(TXT)))!
    await arrive()
    packed.keep()
    expect(fileTabEntry('local', TXT)).toBe(entry)
    expect(entry.scroll).toEqual(packed.pack.file!.scroll)
  })
})

describe('renamed while it is out, then put back', () => {
  for (const [what, from, to, path] of [
    ['its folder, with another tab in it', '/w', '/v', '/v/a.txt'],
    ['the file alone', TXT, '/w/c.txt', '/w/c.txt'],
  ] as const) {
    it(`${what}: its words are in its tab, at the new path`, async () => {
      const f = fakeFile(TXT, 'ab')
      const other = fakeFile('/w/b.txt', 'b')
      f.failSaves('DISK_FULL', 507)
      await start(['S1', '/w/b.txt', TXT])
      typeAtEnd(editOf('local', TXT)!, 'WORDS')
      await wait(1000)
      const packed = (await packTab(keyOf(TXT)))!
      f.move(path)
      if (from === '/w') other.move('/v/b.txt')
      await retargetFiles('local', from, to)
      await arrive()
      // Whether another window has the files is asked for 200 ms.
      await wait(500)
      packed.keep()
      await arrive()
      expect(nameOf(activeTab.value)).toBe(path)
      expect(tabs.value.map(nameOf)).toEqual(['S1', from === '/w' ? '/v/b.txt' : '/w/b.txt', path])
      expect(viewOf(wrapper).state.doc.toString()).toBe('abWORDS')
      f.failSaves(null)
      await editOf('local', path)!.retry()
      await arrive()
      expect(f.text).toBe('abWORDS')
    })
  }
})

describe('where it goes', () => {
  const S4: TabPack = { v: 1, tab: session('S4'), conversation: null }

  it('at a place in a part, on a side of one, or in the current part', async () => {
    await start(['S1', 'S2'])
    unpackTab(S4, { part: currentPart.value, index: 0 })
    expect(shown()).toEqual(['[S4* S1 S2]'])
    await sent('S4')
    unpackTab(S4, { part: currentPart.value, side: 'left' })
    expect(shown()).toEqual(['S1* S2', '[S4*]'])
    await sent('S4')
    showTab(keyOf('S1'))
    unpackTab(S4, null)
    expect(shown()).toEqual(['[S1 S4* S2]'])
  })

  it('open here already: its tab is shown, and what is typed here stays', async () => {
    fakeFile(TXT, 'ab')
    await start(['S1', TXT])
    const pack = await sent(TXT)
    openFile('local', TXT)
    await arrive()
    const view = viewOf(wrapper)
    view.dispatch({ changes: { from: 2, insert: 'here' }, userEvent: 'input.type' })
    const doc = editOf('local', TXT)
    showTab(keyOf('S1'))
    await arrive()
    unpackTab(pack, { part: currentPart.value, side: 'right' })
    await arrive()
    expect(shown()).toEqual([`[S1 ${TXT}*]`])
    expect(editOf('local', TXT)).toBe(doc)
    expect(doc!.text()).toBe('abhere')
  })
})

describe('what cannot be read', () => {
  /** What `TXT` with an unsaved `new ` in front was packed as, `change`d on its way. */
  async function changed(change: (pack: any) => void): Promise<TabPack> {
    fakeFile(TXT, 'ab').failSaves('DISK_FULL', 507)
    await start(['S1', TXT])
    viewOf(wrapper).dispatch({ changes: { from: 0, insert: 'new ' }, userEvent: 'input.type' })
    const pack = await sent(TXT)
    change(pack)
    return pack
  }

  for (const [name, change] of [
    ['another version', (p) => (p.v = 2)],
    ['no tab', (p) => delete p.tab],
    ['a tab of no kind', (p) => (p.tab.kind = 'other')],
    ['a line that is none', (p) => (p.tab.line = 0)],
  ] as [string, (pack: any) => void][]) {
    it(`${name}: nothing happens`, async () => {
      const pack = await changed(change)
      const before = layout.value
      unpackTab(pack, null)
      expect(layout.value).toBe(before)
      expect(editOf('local', TXT)).toBeNull()
    })
  }

  it('nothing at all: nothing happens', async () => {
    await start(['S1'])
    const before = layout.value
    for (const x of [null, undefined, 'x', []]) unpackTab(x as unknown as TabPack, null)
    expect(layout.value).toBe(before)
  })

  for (const [name, change] of [
    ['an undo history of another shape', (p) => (p.edit.history.history = { done: 'x' })],
    ['a selection outside the text', (p) => (p.edit.history.selection.ranges[0].head = 99)],
    ['no undo history', (p) => (p.edit.history = null)],
  ] as [string, (pack: any) => void][]) {
    it(`${name}: the words are there, and cannot be undone`, async () => {
      unpackTab(await changed(change), null)
      await arrive()
      const { state } = viewOf(wrapper)
      expect(state.doc.toString()).toBe('new ab')
      expect(undoDepth(state)).toBe(0)
    })
  }

  it('a save on its way that does not fit: the words are there', async () => {
    unpackTab(await changed((p) => (p.edit.draft.sent = [99, [0, 'x']])), null)
    await arrive()
    expect(editOf('local', TXT)!.text()).toBe('new ab')
  })

  it('words that do not fit, and places that are none: the file opens as any other', async () => {
    const pack = await changed((p) => {
      p.edit.draft.changes = [99]
      p.file = { scroll: { line: -1, offset: 0 }, rendered: 'x', lineShown: 'x', encoding: 1 }
    })
    unpackTab(pack, null)
    expect(fileTabEntry('local', TXT)).toMatchObject({ scroll: null, lineShown: null, encoding: null })
    await arrive()
    expect(viewOf(wrapper).state.doc.toString()).toBe('ab')
  })

  it('how a conversation looked: it shows as any other', async () => {
    await start(['S1'])
    unpackTab({ v: 1, tab: session('S2'), conversation: { openGroups: 1 } as never }, null)
    await arrive()
    expect(nameOf(activeTab.value)).toBe('S2')
    expect(byTest('items').exists()).toBe(true)
  })
})
