// The content of the parts of the main area (PRD-42): each drawn from its tab, and several of them
// on the page together without getting in each other's way. The app draws only the current one, so
// a component of this file draws them all.
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, describe, expect, it } from 'vitest'
import { defineComponent, h, onMounted, reactive, watch, type VNodeChild } from 'vue'
import { createMemoryHistory } from 'vue-router'
import type { Item, Session } from '../src/api'
import ConversationView from '../src/components/conversation/ConversationView.vue'
import { resetConversationCache, startConversationCache } from '../src/conversations'
import { loadDraft } from '../src/draft'
import { startEdits } from '../src/files/edit/drafts'
import { startFileTabs } from '../src/files/fileTabs'
import { trackGone } from '../src/gone'
import { lockState } from '../src/lock'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { watchSignIn } from '../src/sessions'
import { loadState } from '../src/state'
import { startTabs } from '../src/workspace/tabs'
import {
  answer,
  calls,
  COMPACT,
  lastSocket,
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

/** Signed in at `path` with `draw` on the page, and what App starts running. */
async function openPage(path: string, draw: () => VNodeChild) {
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
