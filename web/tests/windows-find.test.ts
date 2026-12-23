// One conversation or file in one place of a group of Hub windows (PRD-42 I8): asked for in another
// window, it is gone to where it is; what an address asks for is brought here with its words.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ToolItem } from '../src/api'
import { loadDraft } from '../src/draft'
import { resetKeepalive } from '../src/files/edit/api'
import { openFolderLink } from '../src/files/extraPanes'
import { fileTabEntry } from '../src/files/fileTabs'
import { panes } from '../src/files/panes'
import { resetPathLinks } from '../src/files/pathLinks'
import { putRecord } from '../src/windows/records'
import { openRightPanel } from '../src/workspace/layout'
import type { Layout } from '../src/workspace/parts'
import { openFile, type Tab, tabKey, tabs } from '../src/workspace/tabs'
import { openNewConversation } from '../src/ui'
import { give, kinds, useAnyCore } from './any-core'
import { fakeFile, typeAtEnd } from './edit-helpers'
import { fakeBrowser, kept } from './edit-windows-helpers'
import {
  answer,
  FakeBroadcastChannel,
  intersectAll,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { part, reload, serveItems, useSplitApp } from './split-helpers'
import { file as entry, LIST, page } from './tree-helpers'
import * as app from './window-app-helpers'
import {
  arrive as arriveOnce,
  blanks,
  conversation,
  fakeWindows,
  file,
  forgetWindows,
  type Opening,
  openWindow,
  wait as waitOnce,
  type Win,
} from './windows-helpers'

useFakeCore()

const G = 'a'.repeat(32)
const ID = 'b'.repeat(32)
const OTHER = 'c'.repeat(32)
const PATH = '/w/a.txt'
const TXT = file(PATH)
const S = (n: number) => conversation(`S${n}`)

const layoutOf = (...tabs: Tab[]): Layout => ({ root: part('a1', ...tabs), current: 'a1' })

describe('between windows', () => {
  beforeEach(() => {
    fakeBrowser()
    fakeWindows()
    resetKeepalive()
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: PATH } })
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

  const openIn = (id: string, more: Opening = {}, group = G) =>
    openWindow({ name: `alweice.${group}.${id}`, moves: true, finds: true, ...more })
  const openMain = (more: Opening = {}) => openIn('main', more)
  /** The detached window `id` with `tabs`, the last one current. */
  async function openDetached(tabs: Tab[], id = ID, more: Opening = {}): Promise<Win> {
    return openIn(id, { setup: (t) => tabs.forEach((x) => t.insertTab(x, null)), ...more })
  }
  async function show(w: Win, ...tabs: Tab[]) {
    for (const t of tabs) await w.go(() => w.insertTab(t, null))
    await arrive()
  }
  async function pick(w: Win, tab: Tab, line?: number) {
    await w.go(() =>
      tab.kind === 'session'
        ? w.openSession(tab.machine, tab.id)
        : w.openFile(tab.machine, tab.path, line),
    )
    await arrive()
  }
  const partsOf = (w: Win) =>
    w.parts.value.map((p) =>
      p.tabs.map((t) => (t.kind === 'file' ? t.path : t.id) + (t === p.active ? '*' : '')).join(' '),
    )
  const addressOf = (w: Win) => w.router.currentRoute.value.fullPath
  const closed = (w: Win) => w.ctx.close.mock.calls.length > 0
  const focused = (w: Win) => vi.mocked(w.ref.focus!).mock.calls.length
  /** The browser finds no window by its name. */
  const findsNone = (w: Win) =>
    w.ctx.open.mockImplementation(() => ({ location: { href: 'about:blank' }, close: vi.fn() }))

  /** What is said in the group; `answers`: someone is there for whoever asks for `OTHER`. */
  function listen(answers = false) {
    const heard: Record<string, unknown>[] = []
    const channel = new FakeBroadcastChannel('alweice-windows')
    const say = (type: string, fields: object) =>
      channel.postMessage({ v: 1, type, group: G, ...fields })
    channel.onmessage = (e) => {
      const m = e.data as Record<string, unknown>
      heard.push(m)
      if (answers && m.type === 'who-is' && m.id === OTHER) say('i-am', { ask: m.ask })
    }
    return {
      of: (type: string) => heard.filter((m) => m.type === type),
      async say(type: string, fields: object) {
        say(type, fields)
        await arrive()
      },
    }
  }
  const leaveRecord = (w: Win, ...tabs: Tab[]) =>
    w.run(() => w.putRecord(OTHER, { v: 1, at: 1, layout: layoutOf(...tabs), bounds: null }))

  /** The file typed into, which cannot be saved. */
  async function typeWords(w: Win, words = 'WORDS') {
    const doc = w.run(() => w.openEdit('local', PATH))
    await arrive()
    await wait(300)
    w.run(() => typeAtEnd(doc, words))
    await wait(1000)
    return doc
  }

  describe('picked in one, and open in another (V1, V7)', () => {
    it.each(['main to detached', 'detached to main', 'detached to detached'])('%s', async (way) => {
      const main = await openMain()
      await show(main, S(1), S(2))
      const one = await openDetached([S(3), S(4)], ID, { opener: main.ref })
      const two = await openDetached([S(5)], OTHER, { opener: main.ref })
      const [from, to, tab, after] = {
        'main to detached': [main, one, S(3), 'S3* S4'],
        'detached to main': [one, main, S(1), 'S1* S2'],
        'detached to detached': [two, one, S(3), 'S3* S4'],
      }[way] as [Win, Win, Tab, string]
      const [before, address] = [partsOf(from), addressOf(from)]
      const heard = listen()
      await pick(from, tab)
      expect(focused(to)).toBe(1)
      expect(heard.of('show')).toHaveLength(1)
      expect(partsOf(to)).toEqual([after])
      expect([partsOf(from), addressOf(from)]).toEqual([before, address])
    })

    it('a file at a line, however its path is spelled (V2)', async () => {
      const main = await openMain()
      await show(main, S(1))
      const one = await openDetached([file('D:\\w\\a.txt'), S(2)], ID, { opener: main.ref })
      for (const w of [main, one]) w.machinesState.localOs = 'windows'
      const heard = listen()
      await pick(main, file('d:\\W\\a.txt'), 7)
      expect(heard.of('show')).toMatchObject([{ to: ID, line: 7 }])
      expect(one.activeTab.value).toEqual({ ...file('D:\\w\\a.txt'), line: 7 })
      expect(one.shown).toHaveLength(2)
      expect(main.shown).toEqual(['S1'])
    })
  })

  describe('it opens here', () => {
    it('open nowhere else, or in another group only (V3)', async () => {
      const main = await openMain()
      const foreign = await openIn('main', { setup: (t) => t.insertTab(S(2), null) }, OTHER)
      expect(await main.run(() => main.goToTab(S(2)))).toBe(false)
      await pick(main, S(2))
      await pick(main, S(3))
      expect(partsOf(main)).toEqual(['S2 S3*'])
      expect(focused(foreign)).toBe(0)
      expect(main.ctx.open).not.toHaveBeenCalled()
    })

    it('the window that had it is gone, and so is its record then (V4)', async () => {
      const main = await openMain()
      leaveRecord(main, S(2))
      await pick(main, S(2))
      expect(main.shown).toEqual([])
      await wait(200)
      expect(main.shown).toEqual(['S2'])
      expect(blanks).toHaveLength(1)
      expect(main.run(() => main.readRecord(OTHER))).toBeNull()
    })

    it('a file picked in a detached window, beside its conversation (V8)', async () => {
      const main = await openMain()
      const one = await openDetached([S(1)], ID, { opener: main.ref })
      await pick(one, TXT)
      expect(partsOf(one)).toEqual([`S1 ${PATH}*`])
      const from = one.currentPart.value
      await one.go(() => one.insertTab(S(2), { part: from, side: 'right' }))
      const beside = one.currentPart.value
      await one.go(() => one.openFile('local', '/w/b.txt', undefined, beside))
      expect(partsOf(one)).toEqual([`S1 ${PATH} /w/b.txt*`, 'S2*'])
      expect(main.shown).toEqual([])
    })
  })

  describe('its window cannot be brought to the front (V5)', () => {
    it('the tab comes here, with its words', async () => {
      fakeFile(PATH, 'ab').failSaves('DISK_FULL', 507)
      const main = await openMain()
      const one = await openDetached([S(2), TXT], ID, { opener: main.ref })
      await typeWords(one)
      findsNone(main)
      const heard = listen()
      await pick(main, TXT, 3)
      expect(heard.of('show')).toEqual([])
      expect(main.tabs.value).toEqual([{ ...TXT, line: 3 }])
      expect(main.editOf('local', PATH)!.text()).toBe('abWORDS')
      expect(one.shown).toEqual(['S2'])
    })

    it('not given within 5 seconds, it opens here', async () => {
      const main = await openMain()
      leaveRecord(main, S(2))
      findsNone(main)
      const heard = listen(true)
      await pick(main, S(2))
      expect(heard.of('want')).toHaveLength(1)
      await wait(4900)
      expect(main.shown).toEqual([])
      await wait(100)
      expect(main.shown).toEqual(['S2'])
    })
  })

  describe('its window did not open again yet (V24)', () => {
    /** The main window loads; the detached one, with `tabs`, is to open a second later. */
    async function loadMain(tabs: Tab[], settle = true) {
      const before = await openMain()
      await show(before, S(1))
      before.run(() => before.putRecord(OTHER, { v: 1, at: 1, layout: layoutOf(...tabs), bounds: null }))
      return before.reload({ moves: true, finds: true }, settle)
    }
    const tabsKept = (w: Win) => {
      const root = w.run(() => w.readRecord(OTHER))?.layout.root
      return root?.kind === 'part' ? root.tabs : null
    }

    it.each([
      ['', true],
      [' before it is known who this window is', false],
    ])('picked%s, the tab opens here, and that window with the others', async (_, isSettled) => {
      const main = await loadMain([S(2), S(3)], isSettled)
      await pick(main, S(2))
      await wait(isSettled ? 200 : 400)
      expect(main.shown).toEqual(['S1', 'S2'])
      expect(main.ctx.open).not.toHaveBeenCalled()
      expect(tabsKept(main)).toEqual([S(2), S(3)])
      await wait(1000)
      expect(blanks.map((b) => b.name)).toEqual([`alweice.${G}.${OTHER}`])
      expect(tabsKept(main)).toEqual([S(3)])
      const one = await openIn(OTHER, { opener: main.ref })
      expect([main.shown, one.shown]).toEqual([['S1', 'S2'], ['S3']])
    })

    it('it is open all the same: it comes to the front', async () => {
      const before = await openMain()
      const one = await openDetached([S(2), S(3)], ID, { opener: before.ref })
      const main = await before.reload({ moves: true, finds: true })
      await pick(main, S(2))
      expect(focused(one)).toBe(1)
      expect(partsOf(one)).toEqual(['S2* S3'])
      expect(main.shown).toEqual([])
    })

    it('it opened, and its page is still to come: it is not closed, and loses no other tab', async () => {
      const main = await loadMain([S(2), S(3)])
      await wait(1000)
      expect(blanks).toHaveLength(1)
      await pick(main, S(2))
      await wait(500)
      expect(blanks).toHaveLength(1)
      expect(blanks[0]!.closed).toBe(false)
      expect(main.shown).toEqual(['S1', 'S2'])
      const one = await openIn(OTHER, { opener: main.ref })
      await wait(2000)
      expect([main.shown, one.shown]).toEqual([['S1', 'S2'], ['S3']])
    })
  })

  describe('told to show a tab', () => {
    it('it does not have by then: it opens in the current part (V6)', async () => {
      const main = await openMain()
      await show(main, S(1), S(2))
      const from = listen()
      await from.say('show', { to: 'main', tab: S(3) })
      expect(partsOf(main)).toEqual(['S1 S2 S3*'])
      await from.say('show', { to: 'main', tab: TXT, line: 4 })
      expect(main.activeTab.value).toEqual({ ...TXT, line: 4 })
    })

    it('what is no such message, or for another window, changes nothing (V17)', async () => {
      const main = await openMain()
      await show(main, S(1), S(2))
      const from = listen()
      const good = { to: 'main', tab: S(1) }
      for (const more of [
        { tab: undefined },
        { tab: { kind: 'session', id: 'S1' } },
        { tab: TXT, line: 0 },
        { tab: TXT, line: '4' },
        { tab: TXT, line: 1.5 },
        { v: 2 },
        { group: OTHER },
        { to: ID },
      ]) {
        await from.say('show', { ...good, ...more })
      }
      expect(partsOf(main)).toEqual(['S1 S2*'])
      await from.say('show', good)
      expect(partsOf(main)).toEqual(['S1* S2'])
    })
  })

  describe('an address of a tab another window has', () => {
    it('it comes here, and no window to the front (V9)', async () => {
      const first = await openMain()
      const one = await openDetached([S(2), S(3), S(4)], ID, { opener: first.ref })
      const heard = listen()
      const main = await first.reload({ path: '/sessions/S2', moves: true, finds: true })
      await arrive()
      expect(partsOf(main)).toEqual(['S2*'])
      expect(one.shown).toEqual(['S3', 'S4'])
      await main.go(() => void main.router.push('/sessions/S3'))
      await arrive()
      expect(partsOf(main)).toEqual(['S2 S3*'])
      expect(addressOf(main)).toBe('/sessions/S3')
      expect(one.shown).toEqual(['S4'])
      expect(heard.of('show')).toEqual([])
      expect(main.ctx.open).not.toHaveBeenCalled()
    })

    it('that window does not answer: it opens here, and is not asked for (V9)', async () => {
      const main = await openMain()
      leaveRecord(main, S(2))
      const heard = listen()
      await main.go(() => void main.router.push('/sessions/S2'))
      expect(main.waitingElsewhere.value).toBe(true)
      await wait(200)
      expect(main.shown).toEqual(['S2'])
      expect(heard.of('want')).toEqual([])
    })

    it('that window does not give it within 5 seconds: it opens here (V9)', async () => {
      const main = await openMain()
      leaveRecord(main, S(2))
      const heard = listen(true)
      await main.go(() => void main.router.push('/sessions/S2'))
      await wait(4900)
      expect(heard.of('want')).toHaveLength(1)
      expect(main.shown).toEqual([])
      await wait(100)
      expect(main.shown).toEqual(['S2'])
    })

    it('a file at a line, with the words that cannot be saved (V22)', async () => {
      fakeFile(PATH, 'ab').failSaves('DISK_FULL', 507)
      const first = await openMain()
      const one = await openDetached([S(2), TXT], ID, { opener: first.ref })
      await typeWords(one)
      const main = await first.reload({ path: '/files/c1?line=2', moves: true, finds: true })
      await arrive()
      await wait(500)
      expect(main.tabs.value).toEqual([{ ...TXT, line: 2 }])
      expect(addressOf(main)).toBe('/files/c1?line=2')
      expect(main.editOf('local', PATH)!.text()).toBe('abWORDS')
      expect(one.shown).toEqual(['S2'])
      expect([...(await kept()).keys()]).toEqual([`${main.storage['alweice-window']} local ${PATH}`])
    })
  })

  describe('going back and forward', () => {
    async function visited() {
      const main = await openMain()
      for (const n of [1, 2, 3]) await pick(main, S(n))
      return main
    }
    async function go(w: Win, step: -1 | 1) {
      await w.go(() => w.router.go(step))
      await arrive()
    }

    it('steps over a tab moved to another window, which keeps it (V12)', async () => {
      const main = await visited()
      expect(main.run(() => main.moveToNewWindow(main.tabKey(S(2))))).toBe(true)
      const one = await openWindow({
        name: blanks[0]!.name,
        opener: main.ref,
        moves: true,
        finds: true,
      })
      await arrive()
      expect([main.shown, one.shown]).toEqual([['S1', 'S3'], ['S2']])
      await go(main, -1)
      expect([partsOf(main), addressOf(main)]).toEqual([['S1* S3'], '/sessions/S1'])
      await go(main, 1)
      expect([partsOf(main), addressOf(main)]).toEqual([['S1 S3*'], '/sessions/S3'])
      expect(partsOf(one)).toEqual(['S2*'])
    })

    it('opens a tab that only a window closed since had', async () => {
      const main = await visited()
      await main.go(() => void main.closeTab(main.tabKey(S(2))))
      const record = { v: 1 as const, at: 1, layout: layoutOf(S(2)), bounds: null, left: 1 }
      main.run(() => main.putRecord(OTHER, record))
      await go(main, -1)
      expect([partsOf(main), addressOf(main)]).toEqual([['S1 S3 S2*'], '/sessions/S2'])
    })

    it('opens a closed tab again (V13)', async () => {
      const main = await visited()
      await main.go(() => void main.closeTab(main.tabKey(S(2))))
      await go(main, -1)
      expect([partsOf(main), addressOf(main)]).toEqual([['S1 S3 S2*'], '/sessions/S2'])
    })
  })

  describe('one tab in two windows', () => {
    it.each([
      ['the detached window gives it up', false, ['S3']],
      ['unless that ended by itself within a second', true, ['S3', 'S1']],
    ])('of the main one and another: %s (V14)', async (_, ends, left) => {
      const main = await openMain()
      await show(main, S(1), S(2))
      const one = await openDetached([S(3)], ID, { opener: main.ref })
      await show(one, S(1))
      await wait(800)
      expect([main.shown, one.shown]).toEqual([
        ['S1', 'S2'],
        ['S3', 'S1'],
      ])
      if (ends) await main.go(() => void main.takeTab(main.tabKey(S(1))))
      await wait(2000)
      expect(main.shown).toEqual(ends ? ['S2'] : ['S1', 'S2'])
      expect(one.shown).toEqual(left)
    })

    it('of two detached ones: the one with the later id gives it up, and closes without tabs (V15)', async () => {
      const main = await openMain()
      const one = await openDetached([S(1)], ID, { opener: main.ref })
      const two = await openDetached([S(1)], OTHER, { opener: main.ref })
      await wait(2000)
      expect(one.shown).toEqual(['S1'])
      expect(two.shown).toEqual([])
      expect([closed(one), closed(two)]).toEqual([false, true])
    })

    it('the other window is gone, and only its record there: it stays', async () => {
      const main = await openMain()
      const two = await openDetached([S(1)], OTHER, { opener: main.ref })
      main.run(() => main.putRecord(ID, { v: 1, at: 1, layout: layoutOf(S(1)), bounds: null }))
      await wait(5000)
      expect(two.shown).toEqual(['S1'])
    })

    it('while it is on its way from a third window it stays', async () => {
      const main = await openMain()
      await show(main, S(1))
      const one = await openDetached([S(2), S(1)], ID, { opener: main.ref })
      one.run(() => void one.askFor({ from: OTHER, key: one.tabKey(S(1)) }))
      await wait(4800)
      expect(one.shown).toEqual(['S2', 'S1'])
      await wait(2000)
      expect(one.shown).toEqual(['S2'])
    })

    it('a file with unsaved words is not given up, and those of the other one stay (V16, V23)', async () => {
      const f = fakeFile(PATH, 'ab')
      f.failSaves('DISK_FULL', 507)
      const main = await openMain()
      await show(main, S(1), TXT)
      await typeWords(main, 'MAIN')
      const one = await openDetached([S(2), TXT], ID, { opener: main.ref })
      const doc = await typeWords(one, 'ONE')
      await wait(5000)
      expect([main.shown, one.shown]).toEqual([
        ['S1', PATH],
        ['S2', PATH],
      ])
      expect(doc.text()).toBe('abONE')

      f.failSaves(null)
      await one.go(() => void doc.retry())
      expect(f.text).toBe('abONE')
      await wait(2000)
      expect(one.shown).toEqual(['S2'])
      expect(main.shown).toEqual(['S1', PATH])
      expect(main.editOf('local', PATH)!.text()).toBe('abMAIN')
      expect([...(await kept()).keys()]).toEqual([`${main.storage['alweice-window']} local ${PATH}`])
    })
  })

  it('a detached window whose last tab went closes', async () => {
    const main = await openMain()
    const one = await openDetached([S(2)], ID, { opener: main.ref })
    await main.go(() => void main.router.push('/sessions/S2'))
    await arrive()
    expect(main.shown).toEqual(['S2'])
    expect(closed(one)).toBe(true)
  })
})

describe('everything that opens a tab, in the app', () => {
  useAnyCore()
  useSplitApp()
  app.useWindowApp()
  beforeEach(resetPathLinks)

  let focus: ReturnType<typeof vi.fn>
  /** This is the main window with S1 and S2; the other one has `tab`, and comes to the front. */
  async function start(tab: Tab) {
    await app.inWindow('main', part('a1', S(1)), part('a2', S(2)))
    putRecord(app.OTHER, { v: 1, at: 1, layout: layoutOf(tab), bounds: null })
    focus = vi.fn()
    app.open.mockImplementation(() => ({ location: { href: 'http://hub/' }, focus }))
    app.othersAnswer()
  }
  const press = async (name: string, text = '') => {
    const found = wrapper.findAll(`[data-test=${name}]`).find((x) => x.text().includes(text))
    if (!found) throw new Error(`no ${name} "${text}"`)
    await found.trigger('click')
    await settle()
  }
  const code = file('/w/src/a.ts')
  const tool: ToolItem = {
    type: 'tool',
    title: 'Edit',
    ok: true,
    kind: 'edit',
    target: code.kind === 'file' ? code.path : '',
    input: null,
    output: null,
    diff: { path: '/w/src/a.ts', oldText: 'old\n', newText: 'new\n' },
    truncated: false,
  }
  /** The answer of S1 names the file it changed. */
  async function openAnswer() {
    kinds['/w/src/a.ts'] = 'file'
    serveItems('S1', [
      { type: 'user', text: 'do it' },
      tool,
      { type: 'assistant', text: 'See `src/a.ts:42`.' },
    ])
    await reload()
    intersectAll()
    await settle()
  }

  const entries: [string, Tab, number | undefined, () => Promise<void>][] = [
    ['a conversation in the sidebar', S(4), undefined, () => press('session', 'S4')],
    [
      'a file in the files panel',
      TXT,
      undefined,
      async () => {
        give(LIST('/w'), page('/w', [entry('a.txt')]))
        openRightPanel()
        await settle()
        await press('tree-item', 'a.txt')
      },
    ],
    [
      'a path in an answer',
      code,
      42,
      async () => {
        await openAnswer()
        await press('path-link', 'src/a.ts:42')
      },
    ],
    [
      'the button of a changed file',
      code,
      undefined,
      async () => {
        await openAnswer()
        await press('changed-file-open')
      },
    ],
    [
      'a link in a Markdown file',
      TXT,
      undefined,
      async () => {
        fakeFile('/w/b.md', '[there](a.txt)')
        kinds[PATH] = 'file'
        openFile('local', '/w/b.md')
        await settle()
        await wrapper.get('[data-test=markdown-scroll] a').trigger('click')
        await settle()
      },
    ],
    [
      'a conversation added',
      S(9),
      undefined,
      async () => {
        answer('GET /api/agents/A1/existing-sessions?cwd=%2Fw', { status: 200, body: { sessions: [] } })
        answer('POST /api/sessions', { status: 200, body: sessionOf('S9') })
        openNewConversation({ cwd: '/w' })
        await settle()
        await wrapper.get('[data-test=new-conversation-form]').trigger('submit')
        await settle()
      },
    ],
  ]
  it.each(entries)('%s (V7)', async (_, tab, line, act) => {
    await start(tab)
    await act()
    expect(focus).toHaveBeenCalledTimes(1)
    expect(app.saidOf('show')).toEqual([
      { v: 1, type: 'show', group: app.G, to: app.OTHER, tab: line ? { ...tab, line } : tab, line },
    ])
    expect(tabs.value.map(tabKey)).not.toContain(tabKey(tab))
  })

  describe('a folder link', () => {
    afterEach(() => {
      panes.extra = []
    })
    const roots = () => panes.extra.map((p) => p.location?.root)
    const storedPanes = () =>
      [localStorage, sessionStorage].flatMap((s) =>
        Object.keys(s).filter((k) => /^alweice-hub-(right-panel|panel|panes)/.test(k)),
      )

    it('in a detached window: the main one comes to the front and is told (V10)', async () => {
      await app.inWindow(app.ID, part('a1', S(1)), part('a2', S(2)))
      const front = vi.fn()
      app.open.mockImplementation(() => ({ location: { href: 'http://hub/' }, focus: front }))
      openFolderLink('local', '/w/docs')
      await app.wait(200)
      expect(app.open.mock.calls).toEqual([['', `alweice.${app.G}.main`]])
      expect(front).toHaveBeenCalledTimes(1)
      expect(app.saidOf('folder')).toEqual([
        { v: 1, type: 'folder', group: app.G, machine: 'local', path: '/w/docs' },
      ])
      expect(roots()).toEqual([])
      expect(storedPanes()).toEqual([])
    })

    it.each([
      ['there, but not found by its name: it is told all the same', true, 1],
      ['gone: nothing happens', false, 0],
    ])('the main window is %s (V21)', async (_, answers, told) => {
      await app.inWindow(app.ID, part('a1', S(1)), part('a2', S(2)))
      if (answers) app.othersAnswer()
      openFolderLink('local', '/w/docs')
      await app.wait(200)
      await app.wait(200)
      expect(app.saidOf('folder')).toHaveLength(told)
      expect(roots()).toEqual([])
    })

    it('the main window shows it in a list of its own (V10)', async () => {
      await app.inWindow('main', part('a1', S(1)), part('a2', S(2)))
      await app.say('folder', { machine: 'local', path: '/w/docs' })
      expect(roots()).toEqual(['/w/docs'])
      expect(wrapper.findAll('[data-test=file-pane]')).toHaveLength(2)
    })

    it('what is no such message, or for another window, changes nothing (V17)', async () => {
      await app.inWindow('main', part('a1', S(1)), part('a2', S(2)))
      const good = { machine: 'local', path: '/w/docs' }
      for (const more of [
        { machine: 1 },
        { path: undefined },
        { v: 2 },
        { group: app.OTHER },
        { to: app.ID },
      ]) {
        await app.say('folder', { ...good, ...more })
      }
      expect(roots()).toEqual([])
    })

    it('is none of the business of another detached window', async () => {
      await app.inWindow(app.ID, part('a1', S(1)), part('a2', S(2)))
      await app.say('folder', { machine: 'local', path: '/w/docs' })
      expect(roots()).toEqual([])
      expect(app.open).not.toHaveBeenCalled()
    })
  })

  it('what was not sent in a conversation given up is there for the window that keeps it (V16)', async () => {
    await app.inWindow(app.ID, part('a1', S(1)), part('a2', S(2)))
    await wrapper.get('[data-part-box=a1] [data-test=chat-input]').setValue('not sent yet')
    putRecord('main', { v: 1, at: 1, layout: layoutOf(S(1)), bounds: null })
    app.othersAnswer()
    window.dispatchEvent(new StorageEvent('storage', { key: null }))
    await app.wait(1000)
    await app.wait(1000)
    expect(tabs.value).toEqual([S(2)])
    expect(loadDraft('local/S1')).toBe('not sent yet')
  })

  it('a file shown at a line is scrolled to it (V2)', async () => {
    fakeFile(PATH, 'one\ntwo\nthree\n')
    await app.inWindow('main', part('a1', S(1), TXT), part('a2', S(2)))
    await app.say('show', { to: 'main', tab: TXT, line: 3 })
    await app.wait(0)
    expect(fileTabEntry('local', PATH).lineShown).toBe(3)
  })
})
