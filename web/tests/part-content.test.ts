// The content of the parts of the main area (PRD-42): each drawn from its tab, and several of them
// on the page together without getting in each other's way. A component of this file draws them all,
// without the rest of the app (split-view.test.ts has that).
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type EffectScope, defineComponent, effectScope, h, nextTick, onMounted, reactive, watch, type VNodeChild } from 'vue'
import { createMemoryHistory } from 'vue-router'
import type { Item, Session } from '../src/api'
import { useCommands } from '../src/commands'
import ConversationView from '../src/components/conversation/ConversationView.vue'
import Sidebar from '../src/components/sidebar/Sidebar.vue'
import NarrowBar from '../src/components/workspace/NarrowBar.vue'
import PartContent from '../src/components/workspace/PartContent.vue'
import {
  peekConversation,
  resetConversationCache,
  startConversationCache,
} from '../src/conversations'
import { loadDraft, saveDraft } from '../src/draft'
import { startEdits } from '../src/files/edit/drafts'
import { fileTabEntry, startFileTabs } from '../src/files/fileTabs'
import { showGoneAt, trackGone } from '../src/gone'
import { lockState } from '../src/lock'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import {
  isShown,
  resetSessions,
  shownSessions,
  startSeenReporter,
  watchSignIn,
} from '../src/sessions'
import { loadState } from '../src/state'
import { focusContent, PART_WIDE_MIN } from '../src/workspace/layout'
import {
  closeTab,
  currentPart,
  moveTab,
  openFile,
  openSession,
  type PartId,
  parts,
  replacedTabs,
  setElsewhere,
  startTabs,
  tabKey,
  TABS_KEY,
  usePart,
} from '../src/workspace/tabs'
import { fakeFile } from './edit-helpers'
import { numbered } from './file-tab-helpers'
import { fakeResizes } from './resize-helpers'
import {
  answer,
  calls,
  COMPACT,
  error,
  intersectAll,
  lastSocket,
  later,
  sessionOf,
  state,
  useFakeCore,
} from './harness'

useFakeCore()

// The test runner blanks CSS imports, so it is read from the disk (this project has no Node types,
// hence the cast).
const fs = (await import('node:fs' as string)) as {
  readFileSync(path: URL, encoding: 'utf8'): string
}
const here = import.meta.url
const styles = fs.readFileSync(new URL('../src/style.css', here), 'utf8')

const agent = {
  id: 'A1',
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}

let page: VueWrapper
let router: ReturnType<typeof makeRouter>
afterEach(() => page?.unmount())

async function settle() {
  for (let i = 0; i < 10; i++) await flushPromises()
}

const allParts = () =>
  parts.value.map((p) =>
    h(PartContent, { key: p.id, part: p, current: p.id === currentPart.value }),
  )

/** Signed in at `path` with `draw` on the page (every part), and what App starts running. */
async function openPage(path: string, draw: () => VNodeChild = allParts, connected = true) {
  resetConversationCache()
  router = makeRouter(createMemoryHistory())
  await router.push(path)
  const Page = defineComponent({
    setup() {
      trackGone(router)
      startTabs(router)
      startFileTabs()
      watchSignIn()
      const ready = () => session.signedIn && session.phase === 'ready' && !lockState.locked
      watch(ready, (now) => {
        if (!now) return
        void startEdits()
        startConversationCache()
        void useCommands().load()
      })
      onMounted(() => void loadState())
      return () => (ready() ? draw() : null)
    },
  })
  page = mount(Page, { global: { plugins: [router] }, attachTo: document.body })
  await settle()
  if (!connected) return
  const socket = lastSocket()
  socket.serverOpen()
  socket.serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

const u = (text: string): Item => ({ type: 'user', text })

/** Answers the list with these conversations, each running and saying its own name. */
function serveSessions(ids: string[], over: Record<string, Partial<Session>> = {}) {
  const list = ids.map((id) => sessionOf(id, { state: 'running', ...over[id] }))
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', { status: 200, body: { sessions: list, seq: 0, run: 'R' } })
  // A code of its own for each file's address, in the order they are asked for.
  answer(
    'POST /api/files/link',
    ...['c1', 'c2', 'c3', 'c4'].map((code) => ({ status: 200, body: { code } })),
  )
  for (const s of list) serveItems(s.id, [u(`says ${s.id}`)], {}, s)
}

function serveItems(
  id: string,
  items: Item[],
  over: Record<string, unknown> = {},
  s: Partial<Session> = {},
) {
  answer(`GET /api/sessions/${id}/items`, {
    status: 200,
    body: {
      items,
      unavailable: false,
      session: sessionOf(id, { state: 'running', ...s }),
      pending: [],
      queued: [],
      turnRunning: false,
      seq: 5,
      models: [
        { id: 'm1', name: 'Small' },
        { id: 'm2', name: 'Big' },
      ],
      model: 'm1',
      modes: [{ id: 'ask', name: 'Ask' }],
      mode: 'ask',
      ...over,
    },
  })
}

const reads = (id: string) => calls.filter((c) => c.path === `/api/sessions/${id}/items`).length
const all = (name: string, within: Element = page.element.parentElement!) => [
  ...within.querySelectorAll<HTMLElement>(`[data-test=${name}]`),
]

const sessionKey = (id: string) => tabKey({ kind: 'session', machine: 'local', id })
const fileKey = (path: string) => tabKey({ kind: 'file', machine: 'local', path })

/** The root of the part that shows the tab `key`. */
function partShowing(key: string): HTMLElement {
  const view = parts.value.find((p) => p.active !== null && tabKey(p.active) === key)
  if (!view) throw new Error(`no part shows ${key}`)
  return partEl(view.id)
}
const partEl = (id: string) => document.querySelector<HTMLElement>(`[data-part="${id}"]`)!
const contentOf = (part: Element) => part.querySelector<HTMLElement>('[data-part-content]')!

/** S1 and S2 side by side, S2's part the current one. */
async function twoConversations(over: Record<string, Partial<Session>> = {}) {
  serveSessions(['S1', 'S2', 'S3'], over)
  await openPage('/sessions/S1')
  openSession('local', 'S2')
  moveTab(sessionKey('S2'), { part: currentPart.value, side: 'right' })
  await settle()
}

/** The editor of the file on the page. */
const editorOf = (path: string) =>
  EditorView.findFromDOM(
    all('text-editor', partShowing(fileKey(path)))[0]!.shadowRoot!.querySelector<HTMLElement>(
      '.cm-content',
    )!,
  )!
const edit = (path: string, insert: string) =>
  editorOf(path).dispatch({ changes: { from: 0, insert }, userEvent: 'input.type' })

function fakeHighlights() {
  const highlights = new Map<string, { ranges: Range[]; priority: number }>()
  class FakeHighlight {
    ranges: Range[]
    priority = 0
    constructor(...ranges: Range[]) {
      this.ranges = ranges
    }
  }
  vi.stubGlobal('Highlight', FakeHighlight)
  vi.stubGlobal('CSS', { highlights })
  return highlights
}

const undo: (() => void)[] = []
afterEach(() => {
  for (const back of undo.splice(0).reverse()) back()
  vi.restoreAllMocks()
})

/**
 * Lays conversations out as a browser would: the scrolled area is 200 px high, and each turn 100
 * px at 800 px wide, higher as it gets narrower.
 */
function layConversationsOut() {
  const size = { width: 800, height: 200, scrollbar: 0 }
  const tops = new WeakMap<Element, number>()
  const isScroller = (el: Element) => (el as HTMLElement).dataset.test === 'scroller'
  const turnsOf = (el: Element) => [...el.querySelectorAll('[data-turn-key]')]
  const turnHeight = () => (100 * 800) / size.width
  const heightOf = (el: Element) => turnsOf(el).length * turnHeight()
  const proto = HTMLElement.prototype
  const define = (name: string, own: PropertyDescriptor) => {
    const before = Object.getOwnPropertyDescriptor(proto, name)
    Object.defineProperty(proto, name, { configurable: true, ...own })
    undo.push(() => {
      if (before) Object.defineProperty(proto, name, before)
      else delete (proto as unknown as Record<string, unknown>)[name]
    })
  }
  const topOf = (el: Element) =>
    Math.max(0, Math.min(tops.get(el) ?? 0, heightOf(el) - size.height))
  define('clientWidth', { get: () => size.width - size.scrollbar })
  define('offsetWidth', { get: () => size.width })
  define('clientHeight', { get: () => size.height })
  define('scrollHeight', {
    get(this: HTMLElement) {
      return isScroller(this) ? Math.max(heightOf(this), size.height) : 0
    },
  })
  define('scrollTop', {
    get(this: HTMLElement) {
      return isScroller(this) ? topOf(this) : (tops.get(this) ?? 0)
    },
    set(this: HTMLElement, y: number) {
      tops.set(this, y)
    },
  })
  define('scrollTo', {
    value(this: HTMLElement, to: ScrollToOptions) {
      this.scrollTop = to.top ?? 0
    },
  })
  define('getBoundingClientRect', {
    value(this: HTMLElement) {
      const scroller = this.closest('[data-test=scroller]')
      // What is in a turn is as high as all of it.
      const turn = this.closest('[data-turn-key]')
      const at = scroller && turn ? turnsOf(scroller).indexOf(turn) : -1
      return at < 0
        ? new DOMRect(0, 0, size.width, size.height)
        : new DOMRect(0, at * turnHeight() - topOf(scroller!), size.width, turnHeight())
    },
  })
  return size
}

function scrollTo(el: HTMLElement, y: number) {
  el.scrollTop = y
  el.dispatchEvent(new Event('scroll'))
}

describe('a conversation given to the view', () => {
  it('is the one of its props, whatever the address, and another one takes its place (V1)', async () => {
    serveSessions(['S1', 'S2', 'S3'])
    const shown = reactive({ machine: 'local', id: 'S1', part: 'a1' as const })
    await openPage('/sessions/S3', () => h(ConversationView, { ...shown }))
    const input = () => all('chat-input')[0] as HTMLTextAreaElement
    expect(all('items').map((e) => e.textContent)).toEqual(['says S1'])

    input().value = 'not sent'
    input().dispatchEvent(new Event('input'))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, cancelable: true }))
    await settle()
    expect(all('find-bar')).toHaveLength(1)

    shown.id = 'S2'
    await settle()
    expect(all('items').map((e) => e.textContent)).toEqual(['says S2'])
    expect(input().value).toBe('')
    expect(all('find-bar')).toHaveLength(0)
    expect(loadDraft('local/S1')).toBe('not sent')

    shown.id = 'S1'
    await settle()
    expect(input().value).toBe('not sent')
    expect(reads('S1')).toBe(1)
  })

  it('shares no id with another one on the page (V2)', async () => {
    serveSessions(['S1', 'S2'])
    await openPage('/', () => [
      h(ConversationView, { machine: 'local', id: 'S1', part: 'a1' }),
      h(ConversationView, { machine: 'local', id: 'S2', part: 'a2' }),
    ])
    for (const input of all('chat-input') as HTMLTextAreaElement[]) {
      input.value = '/'
      input.dispatchEvent(new Event('input'))
    }
    await settle()
    expect(all('slash-option').map((e) => e.dataset.name)).toEqual([COMPACT.name, COMPACT.name])

    const ids = [...document.querySelectorAll('[id]')].map((e) => e.id)
    expect(ids.length).toBeGreaterThan(0)
    expect(new Set(ids).size).toBe(ids.length)
    const views = all('conversation')
    expect(views).toHaveLength(2)
    for (const view of views) {
      const pointing = [...view.querySelectorAll('[aria-controls], [aria-labelledby]')]
      const named = pointing.flatMap((e) =>
        ['aria-controls', 'aria-labelledby'].flatMap((a) => e.getAttribute(a)?.split(' ') ?? []),
      )
      expect(named).toEqual(expect.arrayContaining([expect.stringMatching(/slash-menu$/)]))
      for (const id of named) expect(view.contains(document.getElementById(id))).toBe(true)
    }
  })
})

describe('what a part shows', () => {
  it('draws the conversation or the file of its current tab (V3)', async () => {
    fakeFile('/w/a.txt', 'one')
    serveSessions(['S1'])
    await openPage('/sessions/S1')
    const [first] = parts.value
    openFile('local', '/w/a.txt')
    moveTab(fileKey('/w/a.txt'), { part: first!.id, side: 'right' })
    await settle()

    const roots = [...document.querySelectorAll<HTMLElement>('[data-part]')]
    expect(roots.map((r) => r.dataset.part)).toEqual(parts.value.map((p) => p.id))
    expect(roots).toHaveLength(2)
    for (const root of roots) {
      const [content, ...more] = root.querySelectorAll('[data-part-content]')
      expect(more).toEqual([])
      expect(content!.getAttribute('tabindex')).toBe('-1')
      expect(content!.getAttribute('data-test')).toBe('content')
    }
    const conversation = partShowing(sessionKey('S1'))
    expect(all('items', conversation).map((e) => e.textContent)).toEqual(['says S1'])
    expect(all('file-tab', conversation)).toHaveLength(0)
    const file = partShowing(fileKey('/w/a.txt'))
    expect(all('file-tab', file)).toHaveLength(1)
    expect(all('conversation', file)).toHaveLength(0)
  })

  it('looks at the address only in the current part (V5)', async () => {
    await twoConversations()
    const other = partShowing(sessionKey('S1'))
    const mine = partShowing(sessionKey('S2'))
    answer('POST /api/files/link/resolve', error(404, 'LINK_NOT_FOUND', 'gone'))

    await router.push('/')
    showGoneAt('/')
    await settle()
    expect(all('conversation-gone').map((e) => mine.contains(e))).toEqual([true])
    expect(all('empty').map((e) => mine.contains(e))).toEqual([true])
    expect(all('items', mine)).toHaveLength(0)
    expect(all('items', other).map((e) => e.textContent)).toEqual(['says S1'])

    await router.push('/files/dead')
    await settle()
    expect(all('link-gone').map((e) => mine.contains(e))).toEqual([true])
    expect(all('items', other)).toHaveLength(1)

    // Above a conversation too.
    await router.push('/sessions/S2')
    showGoneAt('/sessions/S2')
    await settle()
    expect(all('conversation-gone').map((e) => mine.contains(e))).toEqual([true])
    expect(all('items', mine)).toHaveLength(1)
  })

  it('shows Loading… in the current part alone while another window is asked (V4)', async () => {
    await twoConversations()
    const other = partShowing(sessionKey('S1'))
    const mine = partShowing(sessionKey('S2'))
    setElsewhere(() => new Promise(() => {}))
    try {
      await router.push('/sessions/S3')
      await settle()
      expect(all('content-loading').map((e) => mine.contains(e))).toEqual([true])
      expect(all('items').map((e) => other.contains(e))).toEqual([true])
    } finally {
      setElsewhere(null)
    }
  })

  it('shows Loading… in every part until the list is there (V6)', async () => {
    await twoConversations()
    const kept = sessionStorage.getItem(TABS_KEY)!
    page.unmount()
    resetSessions()
    sessionStorage.setItem(TABS_KEY, kept)
    const list = later()
    answer('GET /api/sessions', list.reply)
    await openPage('/sessions/S2', allParts, false)
    expect(parts.value).toHaveLength(2)
    expect(all('content-loading')).toHaveLength(2)
    expect(all('conversation')).toHaveLength(0)

    list.give({
      status: 200,
      body: {
        sessions: ['S1', 'S2'].map((id) => sessionOf(id, { state: 'running' })),
        seq: 0,
        run: 'R',
      },
    })
    await settle()
    expect(all('content-loading')).toHaveLength(0)
    expect(all('items').map((e) => e.textContent)).toEqual(['says S1', 'says S2'])
  })

  it('makes a new view for each file (V7)', async () => {
    fakeFile('/w/a.txt', 'one')
    fakeFile('/w/b.txt', 'two')
    serveSessions([])
    await openPage('/')
    openFile('local', '/w/a.txt')
    await settle()
    const a = all('file-tab')[0]
    openFile('local', '/w/b.txt')
    await settle()
    const b = all('file-tab')[0]
    expect(b).not.toBe(a)
    replacedTabs.value++
    await settle()
    expect(all('file-tab')).toHaveLength(1)
    expect(all('file-tab')[0]).not.toBe(b)
  })

  it('takes the focus in the current part, unless it is in there already (V8)', async () => {
    await twoConversations()
    const other = partShowing(sessionKey('S1'))
    const mine = partShowing(sessionKey('S2'))
    contentOf(other).focus()
    focusContent()
    await settle()
    expect(document.activeElement).toBe(contentOf(mine))

    const input = all('chat-input', mine)[0]!
    input.focus()
    focusContent()
    await settle()
    expect(document.activeElement).toBe(input)

    usePart(other.dataset.part as PartId)
    focusContent()
    await settle()
    expect(document.activeElement).toBe(contentOf(other))
  })
})

/** Press a key as the page gets it; whether the page took it from the browser. */
function press(key: string, on: Element = document.body) {
  const e = new KeyboardEvent('keydown', { key, ctrlKey: true, bubbles: true, cancelable: true })
  on.dispatchEvent(e)
  return e.defaultPrevented
}

function type(input: HTMLElement, text: string) {
  ;(input as HTMLInputElement).value = text
  input.dispatchEvent(new Event('input'))
}

const inputOf = (id: string) =>
  all('chat-input', partShowing(sessionKey(id)))[0] as HTMLTextAreaElement
const makeCurrent = (key: string) => usePart(partShowing(key).dataset.part as PartId)

describe('the focus, with several parts', () => {
  it('goes to the draft of the current part only (V9)', async () => {
    await twoConversations()
    const kept = sessionStorage.getItem(TABS_KEY)!
    page.unmount()
    sessionStorage.setItem(TABS_KEY, kept)
    saveDraft('local/S1', 'one')
    saveDraft('local/S2', 'two')
    await openPage('/sessions/S1')
    expect(inputOf('S1').value).toBe('one')
    expect(inputOf('S2').value).toBe('two')
    expect(document.activeElement).toBe(inputOf('S1'))
    page.unmount()

    await openPage('/sessions/S2')
    expect(document.activeElement).toBe(inputOf('S2'))
  })

  it('is not taken by a draft that shows in another part (V9)', async () => {
    await twoConversations()
    saveDraft('local/S1', 'one')
    const list = document.body.appendChild(document.createElement('button'))
    list.focus()
    // S1's part gets a new view for it, the current part staying S2's.
    const target = partShowing(sessionKey('S1')).dataset.part as PartId
    openSession('local', 'S3')
    moveTab(sessionKey('S3'), { part: target })
    makeCurrent(sessionKey('S2'))
    await settle()
    closeTab(sessionKey('S3'))
    await settle()
    expect(inputOf('S1').value).toBe('one')
    expect(document.activeElement).toBe(list)
    list.remove()
  })

  /** What is waited for in S1's part, begun with a press there and answered later. */
  const waits = {
    async compact() {
      const sent = later()
      answer('POST /api/sessions/S1/commands', sent.reply)
      all('compact', partShowing(sessionKey('S1')))[0]!.click()
      await settle()
      return () => sent.give({ status: 202, body: { queueId: 'q1' } })
    },
    async resume() {
      const resumed = later()
      answer('POST /api/sessions/S1/resume', resumed.reply)
      all('resume', partShowing(sessionKey('S1')))[0]!.click()
      await settle()
      return () => {
        serveItems('S1', [u('says S1')])
        resumed.give({ status: 200, body: { session: sessionOf('S1', { state: 'running' }) } })
      }
    },
  }

  describe.each(['compact', 'resume'] as const)('after waiting for %s (V10)', (what) => {
    async function begin() {
      if (what === 'compact') await twoConversations()
      else await twoConversations({ S1: { state: 'ended' } })
      return waits[what]()
    }

    it('goes to the input with nothing focused', async () => {
      const done = await begin()
      ;(document.activeElement as HTMLElement).blur()
      expect(document.activeElement).toBe(document.body)
      done()
      await settle()
      expect(document.activeElement).toBe(inputOf('S1'))
    })

    it('goes to the input from elsewhere in the part', async () => {
      const done = await begin()
      contentOf(partShowing(sessionKey('S1'))).focus()
      done()
      await settle()
      expect(document.activeElement).toBe(inputOf('S1'))
    })

    it('stays in another part', async () => {
      const done = await begin()
      inputOf('S2').focus()
      done()
      await settle()
      expect(document.activeElement).toBe(inputOf('S2'))
    })
  })

  it('goes to the input on cancelling what is queued, unless it is in another part (V10)', async () => {
    serveSessions(['S1', 'S2'])
    serveItems('S1', [u('says S1')], {
      turnRunning: true,
      queued: [{ queueId: 'q1', text: '/compact', command: { name: 'compact' } }],
    })
    answer('DELETE /api/sessions/S1/queue/q1', { status: 204 })
    await openPage('/sessions/S1')
    openSession('local', 'S2')
    moveTab(sessionKey('S2'), { part: currentPart.value, side: 'right' })
    await settle()
    const cancel = all('cancel-queued', partShowing(sessionKey('S1')))[0]!
    inputOf('S2').focus()
    cancel.click()
    expect(document.activeElement).toBe(inputOf('S2'))
    cancel.focus()
    cancel.click()
    expect(document.activeElement).toBe(inputOf('S1'))
  })
})

describe('the keys of the page, with several parts', () => {
  const bars = () =>
    parts.value.map((p) => (p.active?.kind === 'session' ? all('find-bar', partEl(p.id)).length : null))

  it('Ctrl+F opens the bar of the current part, wherever the focus is (V11)', async () => {
    await twoConversations()
    inputOf('S1').focus()
    expect(press('f', inputOf('S1'))).toBe(true)
    await settle()
    expect(bars()).toEqual([0, 1])

    makeCurrent(sessionKey('S1'))
    await settle()
    expect(press('f')).toBe(true)
    await settle()
    expect(bars()).toEqual([1, 0])

    // A field outside every part: the browser's.
    const outside = document.body.appendChild(document.createElement('input'))
    expect(press('f', outside)).toBe(false)
    outside.remove()
  })

  it('Ctrl+F is the browser\'s with a file in the current part (V11)', async () => {
    fakeFile('/w/a.txt', 'one')
    await twoConversations()
    openFile('local', '/w/a.txt')
    await settle()
    expect(partShowing(fileKey('/w/a.txt')).dataset.part).toBe(currentPart.value)
    expect(press('f')).toBe(false)
    expect(press('f', inputOf('S1'))).toBe(false)
    await settle()
    expect(all('find-bar')).toHaveLength(0)
  })

  it('the highlights are of the bar opened last (V12)', async () => {
    const highlights = fakeHighlights()
    const found = () => highlights.get('find-all')?.ranges.map((r) => r.startContainer.textContent)
    await twoConversations()
    press('f')
    await settle()
    type(all('find-input')[0]!, 'says')
    await settle()
    expect(found()).toEqual(['says S2'])

    makeCurrent(sessionKey('S1'))
    await settle()
    press('f')
    await settle()
    expect(bars()).toEqual([1, 0])
    expect(found()).toEqual([])
    type(all('find-input')[0]!, 'says')
    await settle()
    expect(found()).toEqual(['says S1'])

    // The one closed before goes: another conversation takes its place, then its part goes.
    openSession('local', 'S3')
    moveTab(sessionKey('S3'), { part: partShowing(sessionKey('S2')).dataset.part as PartId })
    await settle()
    expect(found()).toEqual(['says S1'])
    await closeTab(sessionKey('S2'))
    await closeTab(sessionKey('S3'))
    await settle()
    expect(parts.value).toHaveLength(1)
    expect(found()).toEqual(['says S1'])
  })

  it('Ctrl+S saves the file of the current part only (V13)', async () => {
    const a = fakeFile('/w/a.txt', 'one')
    const b = fakeFile('/w/b.txt', 'two')
    serveSessions(['S1'])
    await openPage('/')
    openFile('local', '/w/a.txt')
    openFile('local', '/w/b.txt')
    moveTab(fileKey('/w/b.txt'), { part: currentPart.value, side: 'right' })
    await settle()
    for (const path of ['/w/a.txt', '/w/b.txt']) edit(path, '!')
    expect(press('s')).toBe(true)
    await settle()
    expect([a.text, b.text]).toEqual(['one', '!two'])

    openSession('local', 'S1')
    await settle()
    // The view of b.txt saved as it went; a.txt is not to be saved from a conversation.
    expect(press('s')).toBe(false)
    await settle()
    expect(a.text).toBe('one')
    makeCurrent(fileKey('/w/a.txt'))
    await settle()
    expect(press('s')).toBe(true)
    await settle()
    expect(a.text).toBe('!one')
  })
})

describe('a file picked in a part (V14)', () => {
  it.each([
    ['an answer', 'path-link', { type: 'assistant', text: 'See `src/a.ts`.' } as Item],
    [
      'a changed file',
      'changed-file-open',
      {
        type: 'tool',
        title: 'Edit src/a.ts',
        ok: true,
        kind: 'edit',
        target: 'src/a.ts',
        input: null,
        output: '',
        diff: null,
        truncated: false,
      } as Item,
    ],
  ])('from %s opens in the other part, the conversation staying', async (_, button, item) => {
    fakeFile('/w/src/a.ts', 'one')
    serveSessions(['S1', 'S2'])
    serveItems('S1', [u('do it'), item, { type: 'assistant', text: 'ok' }])
    await openPage('/sessions/S1')
    openSession('local', 'S2')
    moveTab(sessionKey('S2'), { part: currentPart.value, side: 'right' })
    makeCurrent(sessionKey('S1'))
    await settle()
    intersectAll()
    await settle()
    const conversation = partShowing(sessionKey('S1'))
    all(button, conversation)[0]!.click()
    await settle()
    expect(partShowing(sessionKey('S1'))).toBe(conversation)
    expect(partShowing(fileKey('/w/src/a.ts'))).not.toBe(conversation)
    expect(parts.value).toHaveLength(2)
  })

  it('from a Markdown file opens in the same part', async () => {
    fakeFile('/w/a.md', '[b](b.txt)')
    fakeFile('/w/b.txt', 'two')
    serveSessions(['S1'])
    await openPage('/sessions/S1')
    openFile('local', '/w/a.md')
    moveTab(fileKey('/w/a.md'), { part: currentPart.value, side: 'right' })
    await settle()
    const file = partShowing(fileKey('/w/a.md'))
    file.querySelector<HTMLElement>('[data-test=markdown-body] a')!.click()
    await settle()
    expect(partShowing(fileKey('/w/b.txt'))).toBe(file)
  })
})

describe('a tab moved to another part (V15)', () => {
  // The parts are drawn in the order they were made, so one way the part it goes to is first.
  it.each([
    ['made later', 0, 1],
    ['made earlier', 1, 0],
  ])('goes on as it was left, in a part %s', async (_, from, to) => {
    layConversationsOut()
    // What is above is drawn a few ms at a time: a slow machine would not be done with it here.
    vi.spyOn(performance, 'now').mockReturnValue(0)
    serveSessions(['S1', 'S2', 'S3'])
    serveItems('S1', [
      ...Array.from({ length: 6 }, (_, i) => u(`turn ${i}`)),
      ...[1, 2].map(
        (n) =>
          ({
            type: 'tool',
            title: `Run ${n}`,
            ok: true,
            kind: 'execute',
            target: `run ${n}`,
            input: null,
            output: 'fine',
            diff: null,
            truncated: false,
          }) as Item,
      ),
      ...Array.from({ length: 6 }, (_, i) => u(`later ${i}`)),
    ])
    await openPage('/sessions/S2')
    openSession('local', 'S3')
    moveTab(sessionKey('S3'), { part: currentPart.value, side: 'right' })
    const ids = parts.value.map((p) => p.id)
    openSession('local', 'S1')
    moveTab(sessionKey('S1'), { part: ids[from]! })
    await settle()
    const view = () => partShowing(sessionKey('S1'))
    const scroller = () => all('scroller', view())[0]!
    all('group-summary', view())[0]!.click()
    scrollTo(scroller(), 250)
    await settle()
    type(inputOf('S1'), 'just typed')

    moveTab(sessionKey('S1'), { part: ids[to]! })
    // One update: nothing is left for a frame to show in between.
    await nextTick()
    expect(view().dataset.part).toBe(ids[to])
    expect(all('conversation', view())).toHaveLength(1)
    await settle()
    expect(inputOf('S1').value).toBe('just typed')
    expect(all('group-summary', view())[0]!.getAttribute('aria-expanded')).toBe('true')
    expect(peekConversation('S1')!.ui!.anchor).toEqual({ block: '2', offset: -50 })
    expect(scroller().scrollTop).toBe(250)
    expect(reads('S1')).toBe(1)
    expect(all('conversation')).toHaveLength(2)
  })

  it.each([
    ['made later', 0, 1],
    ['made earlier', 1, 0],
  ])('a file shows from where it was, in a part %s', async (_, from, to) => {
    fakeFile('/w/a.txt', numbered(300))
    serveSessions(['S2', 'S3'])
    await openPage('/sessions/S2')
    openSession('local', 'S3')
    moveTab(sessionKey('S3'), { part: currentPart.value, side: 'right' })
    const ids = parts.value.map((p) => p.id)
    openFile('local', '/w/a.txt')
    moveTab(fileKey('/w/a.txt'), { part: ids[from]! })
    await settle()
    const editor = editorOf('/w/a.txt')
    // Measures the lines, which the place is worked out from.
    editor.lineBlockAtHeight(0)
    editor.scrollDOM.scrollTop = editor.lineBlockAt(editor.state.doc.line(101).from).top + 5
    const scrolls = vi.spyOn(EditorView, 'scrollIntoView')

    moveTab(fileKey('/w/a.txt'), { part: ids[to]! })
    await settle()
    expect(partShowing(fileKey('/w/a.txt')).dataset.part).toBe(ids[to])
    expect(fileTabEntry('local', '/w/a.txt').scroll).toEqual({ line: 100, offset: 5 })
    expect(scrolls.mock.calls.at(-1)).toEqual([
      editor.state.doc.line(101).from,
      expect.objectContaining({ y: 'start', yMargin: -5 }),
    ])
  })

  it('goes on as it was left when its part goes with it', async () => {
    await twoConversations()
    type(inputOf('S2'), 'just typed')
    moveTab(sessionKey('S2'), { part: partShowing(sessionKey('S1')).dataset.part as PartId })
    await settle()
    expect(parts.value).toHaveLength(1)
    expect(inputOf('S2').value).toBe('just typed')
    expect(reads('S2')).toBe(1)
  })
})

describe('what is seen, with several parts', () => {
  let scope: EffectScope | null = null
  const startReporter = () => {
    scope = effectScope()
    scope.run(() => startSeenReporter())
  }
  const setVisibility = (value: 'visible' | 'hidden') => {
    Object.defineProperty(document, 'visibilityState', { value, configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
  }
  const setWidth = (value: number) => {
    Object.defineProperty(window, 'innerWidth', { value, configurable: true })
    window.dispatchEvent(new Event('resize'))
  }
  afterEach(() => {
    scope?.stop()
    setVisibility('visible')
    setWidth(1024)
  })

  const seen = () =>
    calls.filter((c) => c.method === 'POST' && c.path.endsWith('/seen')).map((c) => c.path)
  const shownIds = () => shownSessions.value.map((s) => s.id).sort()
  let seq = 10
  function finished(id: string, attention: 'done' | 'failed') {
    lastSocket().serverSend({
      machine: 'local',
      seq: ++seq,
      type: 'session.patch',
      session: id,
      data: { attention },
    })
  }

  beforeEach(() => {
    for (const id of ['S1', 'S2']) answer(`POST /api/sessions/${id}/seen`, { status: 204 })
  })

  it('is every conversation shown, told once each (V16)', async () => {
    await twoConversations({ S1: { attention: 'done' }, S2: { attention: 'failed' } })
    startReporter()
    await settle()
    expect(shownIds()).toEqual(['S1', 'S2'])
    expect([isShown('local', 'S1'), isShown('local', 'S3'), isShown('a', 'S1')]).toEqual([
      true,
      false,
      false,
    ])
    expect(seen().sort()).toEqual(['/api/sessions/S1/seen', '/api/sessions/S2/seen'])
  })

  it('is told once each when both results come in one update (V16)', async () => {
    await twoConversations()
    startReporter()
    await settle()
    expect(seen()).toEqual([])
    finished('S1', 'done')
    finished('S2', 'done')
    await settle()
    expect(seen().sort()).toEqual(['/api/sessions/S1/seen', '/api/sessions/S2/seen'])
    // Only the one that changed.
    finished('S1', 'failed')
    await settle()
    expect(seen()).toHaveLength(3)
    expect(seen()[2]).toBe('/api/sessions/S1/seen')
  })

  it('is nothing in the background or locked, and what shows on a narrow screen or on / (V17)', async () => {
    await twoConversations({ S1: { attention: 'done' } })
    setVisibility('hidden')
    startReporter()
    expect(shownIds()).toEqual([])
    setWidth(767)
    setVisibility('visible')
    await settle()
    expect(shownIds()).toEqual(['S2'])
    expect(seen()).toEqual([])
    lockState.locked = true
    expect(shownIds()).toEqual([])
    lockState.locked = false
    await settle()
    expect(shownIds()).toEqual(['S2'])

    await router.push('/')
    await settle()
    expect(shownIds()).toEqual([])
    expect(seen()).toEqual([])
    setWidth(768)
    expect(shownIds()).toEqual(['S1'])
  })

  it('is not what another window is asked about, though its part had a tab (V17)', async () => {
    await twoConversations()
    startReporter()
    setElsewhere(() => new Promise(() => {}))
    try {
      await router.push('/sessions/S3')
      await settle()
      expect(shownIds()).toEqual(['S1'])
    } finally {
      setElsewhere(null)
    }
  })

  it('shows no result in the sidebar or the narrow bar; one card is the current one (V19)', async () => {
    serveSessions(['S1', 'S2', 'S3'], {
      S1: { attention: 'done' },
      S2: { attention: 'failed' },
      S3: { attention: 'done' },
    })
    startReporter()
    await openPage('/sessions/S1', () => [h(Sidebar, { width: 280 }), h(NarrowBar), ...allParts()])
    openSession('local', 'S2')
    moveTab(sessionKey('S2'), { part: currentPart.value, side: 'right' })
    await settle()
    const cards = all('session')
    const status = (id: string) =>
      cards.find((c) => c.getAttribute('href') === `/sessions/${id}`)!.dataset.status
    expect(['S1', 'S2', 'S3'].map(status)).toEqual(['idle', 'idle', 'done'])
    expect(all('narrow-bar')[0]!.querySelector('[role=img]')!.getAttribute('aria-label')).toBe('Idle')
    const current = cards.filter((c) => c.getAttribute('aria-current') === 'page')
    expect(current.map((c) => c.getAttribute('href'))).toEqual(['/sessions/S2'])
  })
})

describe('a conversation whose width changes (V20)', () => {
  async function opened() {
    const size = layConversationsOut()
    const { resized, frame } = fakeResizes()
    serveSessions(['S1'])
    serveItems('S1', Array.from({ length: 12 }, (_, i) => u(`turn ${i}`)))
    await openPage('/sessions/S1')
    resized()
    const scroller = all('scroller')[0]!
    /** How far the turn `key` is from the top of what shows. */
    const topOf = (key: number) =>
      scroller.querySelector(`[data-turn-key="${key}"]`)!.getBoundingClientRect().top
    const atBottom = () =>
      scroller.scrollTop === scroller.scrollHeight - scroller.clientHeight
    return { size, resized, frame, scroller, topOf, atBottom }
  }

  it('keeps a reader at the bottom there', async () => {
    const { size, resized, atBottom } = await opened()
    expect(atBottom()).toBe(true)
    size.width = 400
    expect(atBottom()).toBe(false)
    resized()
    expect(atBottom()).toBe(true)
    size.width = 1600
    resized()
    expect(atBottom()).toBe(true)
  })

  it('keeps the turn at the top of one scrolled up where it was', async () => {
    const { size, resized, frame, scroller, topOf } = await opened()
    scrollTo(scroller, 330)
    frame()
    expect(topOf(3)).toBe(-30)
    for (const width of [400, 500, 450, 800]) {
      size.width = width
      // As the browser may, before the change of width is told.
      scrollTo(scroller, scroller.scrollTop + 40)
      frame()
      resized()
      expect(topOf(3)).toBe(-30)
      scrollTo(scroller, scroller.scrollTop)
      frame()
    }
  })

  it('goes by how much was read of what is taller than the screen, there and back (V26)', async () => {
    const { size, resized, frame, scroller, topOf } = await opened()
    scrollTo(scroller, 330)
    frame()
    for (const [width, top] of [[200, -120], [100, -240], [800, -30]] as const) {
      size.width = width
      resized()
      expect(topOf(3)).toBe(top)
      scrollTo(scroller, scroller.scrollTop)
      frame()
    }
    // Wider, 30 px would be past all of it.
    size.width = 1600
    resized()
    expect(topOf(3)).toBe(-15)
  })

  it('goes by the last scroll, not by an event that came while it was narrow', async () => {
    const { size, resized, frame, scroller, topOf } = await opened()
    scrollTo(scroller, 330)
    frame()
    size.width = 400
    resized()
    scrollTo(scroller, scroller.scrollTop)
    frame()
    const line = scroller.querySelector('[data-turn-key="3"]')!
    // As git's answer for the folder of a conversation just added: it changes nothing shown.
    lastSocket().serverSend({
      machine: 'local',
      seq: 6,
      type: 'session.patch',
      session: 'S1',
      data: { folder: null },
    })
    await settle()
    frame()
    expect(scroller.contains(line)).toBe(true)
    size.width = 1600
    resized()
    expect(topOf(3)).toBe(-15)
  })

  it('goes by the whole turn once what was at the top is gone', async () => {
    const { size, resized, frame, scroller, topOf } = await opened()
    scrollTo(scroller, 330)
    frame()
    for (const el of scroller.querySelectorAll('[data-turn-key="3"] > *')) el.remove()
    size.width = 400
    resized()
    expect(topOf(3)).toBe(-30)
  })

  it('scrolls nothing when only a scrollbar comes, as a group is opened', async () => {
    const { size, resized, scroller } = await opened()
    // Near enough to the bottom to be followed there.
    scrollTo(scroller, scroller.scrollTop - 50)
    const top = scroller.scrollTop
    size.scrollbar = 7
    resized()
    expect(scroller.scrollTop).toBe(top)
  })

  it('scrolls nothing for one scrolled up when only the height changes', async () => {
    const { size, resized, frame, scroller, atBottom } = await opened()
    scrollTo(scroller, 330)
    frame()
    size.height = 150
    resized()
    expect(scroller.scrollTop).toBe(330)

    scrollTo(scroller, 2000)
    frame()
    size.height = 100
    resized()
    expect(atBottom()).toBe(true)
  })
})

describe('a part laid out by its own width (V22)', () => {
  const classesOf = (name: string) => [...all(name)[0]!.classList]

  it('is the container of what is in it, which says how it looks where it is narrow', async () => {
    serveSessions(['S1'])
    serveItems('S1', [u('one')], { turnRunning: true, queued: [{ queueId: 'q1', text: 'two' }] })
    await openPage('/sessions/S1')
    press('f')
    await settle()
    expect([...partShowing(sessionKey('S1')).classList]).toContain('@container/part')
    expect(classesOf('conversation-body')).toEqual(
      expect.arrayContaining(['part-narrow:px-3.5', 'part-narrow:pt-4']),
    )
    expect([...all('chat')[0]!.parentElement!.classList]).toEqual(
      expect.arrayContaining(['part-narrow:px-3', 'part-narrow:pb-3']),
    )
    expect(classesOf('find-bar')).toContain('part-narrow:right-2')
    expect(classesOf('find-input')).toContain('part-narrow:w-36')
    expect(document.querySelectorAll('.part-narrow\\:max-w-\\[92\\%\\]')).toHaveLength(2)
    // Nothing in a part goes by the width of the window.
    expect(page.element.parentElement!.innerHTML).not.toMatch(/[" ](max-)?md:/)
  })

  it('is as narrow in the styles as in the code', () => {
    const widths = [...styles.matchAll(/@container part \(width (<|>=) (\d+)px\)/g)].map((m) => [
      m[1],
      Number(m[2]),
    ])
    expect(widths).toEqual([
      ['<', PART_WIDE_MIN],
      ['>=', PART_WIDE_MIN],
    ])
  })
})
