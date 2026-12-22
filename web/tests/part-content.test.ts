// The content of the parts of the main area (PRD-42): each drawn from its tab, and several of them
// on the page together without getting in each other's way. The app draws only the current one, so
// a component of this file draws them all.
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, describe, expect, it } from 'vitest'
import { defineComponent, h, onMounted, reactive, watch, type VNodeChild } from 'vue'
import { createMemoryHistory } from 'vue-router'
import type { Item, Session } from '../src/api'
import ConversationView from '../src/components/conversation/ConversationView.vue'
import PartContent from '../src/components/workspace/PartContent.vue'
import { resetConversationCache, startConversationCache } from '../src/conversations'
import { loadDraft } from '../src/draft'
import { startEdits } from '../src/files/edit/drafts'
import { startFileTabs } from '../src/files/fileTabs'
import { showGoneAt, trackGone } from '../src/gone'
import { lockState } from '../src/lock'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { resetSessions, watchSignIn } from '../src/sessions'
import { loadState } from '../src/state'
import { focusContent } from '../src/workspace/layout'
import {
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
import {
  answer,
  calls,
  COMPACT,
  error,
  lastSocket,
  later,
  sessionOf,
  state,
  useFakeCore,
} from './harness'

useFakeCore()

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
function serveSessions(ids: string[], over: Partial<Session> = {}) {
  const list = ids.map((id) => sessionOf(id, { state: 'running', ...over }))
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
async function twoConversations() {
  serveSessions(['S1', 'S2', 'S3'])
  await openPage('/sessions/S1')
  openSession('local', 'S2')
  moveTab(sessionKey('S2'), { part: currentPart.value, side: 'right' })
  await settle()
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
