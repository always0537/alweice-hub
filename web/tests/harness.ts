// What every web test shares: a fake `fetch` that answers from a queue per `METHOD /path` and
// records each call, and mounting the app on a memory router. `calls`, `wrapper` and `router`
// are live bindings: importers always see the current ones.
import { afterEach, beforeEach, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, type Router } from 'vue-router'
import App from '../src/App.vue'
import { makeRouter } from '../src/router'
import type { Session } from '../src/api'
import { resetSession } from '../src/session'

export type Reply = { status: number; body?: unknown } | 'network-error' | 'pending'
export type Call = { method: string; path: string; headers: Record<string, string>; body?: string }

export let calls: Call[] = []
let replies: Record<string, Reply[]> = {}

/** Queues answers for `METHOD /path`; the last one repeats. */
export function answer(key: string, ...r: Reply[]) {
  replies[key] = r
}

export const state = (passwordSet: boolean, signedIn: boolean, api = 1) => ({
  status: 200,
  body: { api, passwordSet, signedIn },
})
export const error = (status: number, code: string, message: string) => ({
  status,
  body: { error: { code, message } },
})

export function fakeFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const method = init.method ?? 'GET'
  calls.push({
    method,
    path,
    headers: (init.headers ?? {}) as Record<string, string>,
    body: init.body as string | undefined,
  })
  const queue = replies[`${method} ${path}`] ?? []
  const reply = queue.length > 1 ? queue.shift()! : queue[0]
  if (reply === undefined) throw new Error(`no answer for ${method} ${path}`)
  if (reply === 'network-error') return Promise.reject(new TypeError('Failed to fetch'))
  // Never settles, also not when the request is aborted.
  if (reply === 'pending') return new Promise(() => {})
  const body = reply.body === undefined ? null : JSON.stringify(reply.body)
  return Promise.resolve(new Response(body, { status: reply.status }))
}

export let wrapper: VueWrapper
export let router: Router

export async function open(path: string) {
  router = makeRouter(createMemoryHistory())
  // Done before mounting: otherwise the router's own first navigation (to /) can win.
  await router.push(path)
  wrapper = mount(App, { global: { plugins: [router] }, attachTo: document.body })
  await settle()
}

export async function settle() {
  for (let i = 0; i < 5; i++) {
    await flushPromises()
    await router.isReady()
  }
}

export async function signIn(password: string) {
  await wrapper.find('input[type=password]').setValue(password)
  await wrapper.find('form').trigger('submit')
  await settle()
}

/** The first button whose text is `text`. */
export function button(text: string) {
  const found = wrapper.findAll('button').find((b) => b.text() === text)
  if (!found) throw new Error(`no button "${text}"`)
  return found
}

export const KINDS = {
  kinds: [
    { kind: 'claude', kindName: 'Claude Code', customDir: true },
    { kind: 'agy', kindName: 'Antigravity CLI', customDir: false },
  ],
}

/** A session as the core describes it. */
export const sessionOf = (id: string, over: Partial<Session> = {}): Session => ({
  id,
  agentId: 'A1',
  agentName: 'work',
  kindName: 'Claude Code',
  agentSessionId: `agent-${id}`,
  cwd: '/w',
  title: `Title ${id}`,
  updatedAt: 1765000000,
  ...over,
})

/** Installs the fake `fetch` around every test, with what the signed-in app asks for. */
export function useFakeCore() {
  beforeEach(() => {
    calls = []
    replies = {}
    resetSession()
    vi.stubGlobal('fetch', vi.fn(fakeFetch))
    // What the agent page and the sidebar ask for, unless a test says otherwise.
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/agent-kinds', { status: 200, body: KINDS })
    answer('GET /api/agents/scan', { status: 200, body: { clis: [], candidates: [] } })
    answer('GET /api/sessions', { status: 200, body: { sessions: [] } })
  })

  afterEach(() => {
    wrapper?.unmount()
    vi.unstubAllGlobals()
  })
}
