import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, type Router } from 'vue-router'
import App from '../src/App.vue'
import { makeRouter } from '../src/router'
import { resetSession } from '../src/session'
import { texts } from '../src/texts'

type Reply = { status: number; body?: unknown } | 'network-error' | 'pending'
type Call = { method: string; path: string; headers: Record<string, string>; body?: string }

let calls: Call[] = []
let replies: Record<string, Reply[]> = {}

/** Queues answers for `METHOD /path`; the last one repeats. */
function answer(key: string, ...r: Reply[]) {
  replies[key] = r
}

const state = (passwordSet: boolean, signedIn: boolean, api = 1) => ({
  status: 200,
  body: { api, passwordSet, signedIn },
})
const error = (status: number, code: string, message: string) => ({
  status,
  body: { error: { code, message } },
})

function fakeFetch(path: string, init: RequestInit = {}): Promise<Response> {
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
  if (reply === 'pending') return new Promise(() => {})
  const body = reply.body === undefined ? null : JSON.stringify(reply.body)
  return Promise.resolve(new Response(body, { status: reply.status }))
}

let wrapper: VueWrapper
let router: Router

async function open(path: string) {
  router = makeRouter(createMemoryHistory())
  router.push(path)
  wrapper = mount(App, { global: { plugins: [router] }, attachTo: document.body })
  await settle()
}

async function settle() {
  for (let i = 0; i < 5; i++) {
    await flushPromises()
    await router.isReady()
  }
}

async function signIn(password: string) {
  await wrapper.find('input[type=password]').setValue(password)
  await wrapper.find('form').trigger('submit')
  await settle()
}

beforeEach(() => {
  calls = []
  replies = {}
  resetSession()
  vi.stubGlobal('fetch', vi.fn(fakeFetch))
})

afterEach(() => {
  wrapper?.unmount()
  vi.unstubAllGlobals()
})

describe('loading', () => {
  it('shows Loading… while the state is on its way', async () => {
    answer('GET /api/auth/state', 'pending')
    await open('/agents')
    expect(wrapper.text()).toContain(texts.loading)
    expect(wrapper.find('form').exists()).toBe(false)
  })
})

describe('no password', () => {
  it('only shows how to set one', async () => {
    answer('GET /api/auth/state', state(false, false))
    await open('/agents')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.text()).toContain(
      'Set a password first: run alweice-hub password set in a terminal.',
    )
    expect(wrapper.find('form').exists()).toBe(false)
  })

  it('switches to that text when login answers NO_PASSWORD', async () => {
    answer('GET /api/auth/state', state(true, false))
    answer(
      'POST /api/auth/login',
      error(403, 'NO_PASSWORD', 'Set a password first: run alweice-hub password set in a terminal.'),
    )
    await open('/login')
    await signIn('whatever1')
    expect(wrapper.find('[data-test=no-password]').exists()).toBe(true)
    expect(wrapper.find('form').exists()).toBe(false)
  })
})

describe('login form', () => {
  it('has a Password field and a Sign in button', async () => {
    answer('GET /api/auth/state', state(true, false))
    await open('/login')
    expect(wrapper.find('label[for=password]').text()).toBe('Password')
    expect(wrapper.find('input#password').attributes('type')).toBe('password')
    expect(wrapper.find('button[type=submit]').text()).toBe('Sign in')
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })

  it('shows Wrong password. from the core', async () => {
    answer('GET /api/auth/state', state(true, false))
    answer('POST /api/auth/login', error(401, 'WRONG_PASSWORD', 'Wrong password.'))
    await open('/login')
    await signIn('not it')
    expect(wrapper.find('[data-test=login-error]').text()).toBe('Wrong password.')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })

  it('shows the lock message from the core', async () => {
    answer('GET /api/auth/state', state(true, false))
    answer(
      'POST /api/auth/login',
      error(429, 'TOO_MANY_ATTEMPTS', 'Too many attempts. Try again in a minute.'),
    )
    await open('/login')
    await signIn('not it')
    expect(wrapper.find('[data-test=login-error]').text()).toBe(
      'Too many attempts. Try again in a minute.',
    )
  })

  it('signs in with a JSON POST and shows Agents', async () => {
    answer('GET /api/auth/state', state(true, false), state(true, true))
    answer('POST /api/auth/login', { status: 204 })
    await open('/login')
    await signIn('the password')
    const post = calls.find((c) => c.method === 'POST')!
    expect(post.path).toBe('/api/auth/login')
    expect(post.headers['Content-Type']).toBe('application/json')
    expect(JSON.parse(post.body!)).toEqual({ password: 'the password' })
    expect(router.currentRoute.value.path).toBe('/agents')
    expect(wrapper.find('h1').text()).toBe('Agents')
  })
})

describe('signed in', () => {
  it('/ goes to /agents with a title and Sign out', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/')
    expect(router.currentRoute.value.path).toBe('/agents')
    expect(wrapper.find('h1').text()).toBe('Agents')
    expect(wrapper.find('button').text()).toBe('Sign out')
  })

  it('/login goes to /agents', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/login')
    expect(router.currentRoute.value.path).toBe('/agents')
  })

  it('Sign out calls logout as JSON and returns to /login without a notice', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/auth/logout', { status: 204 })
    await open('/agents')
    await wrapper.find('button').trigger('click')
    await settle()
    const post = calls.find((c) => c.method === 'POST')!
    expect(post.path).toBe('/api/auth/logout')
    expect(post.headers['Content-Type']).toBe('application/json')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('form').exists()).toBe(true)
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })
})

describe('signed out by the core', () => {
  it('a 401 returns to /login with the notice', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/auth/logout', error(401, 'UNAUTHORIZED', 'Sign in first.'))
    await open('/agents')
    await wrapper.find('button').trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('[data-test=signed-out]').text()).toBe('Signed out. Please sign in again.')
  })

  it('signedIn:false on /agents goes to /login without the notice', async () => {
    answer('GET /api/auth/state', state(true, false))
    await open('/agents')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('form').exists()).toBe(true)
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })
})

describe('the core cannot be reached', () => {
  it('shows the message with Retry, and Retry asks again', async () => {
    answer('GET /api/auth/state', 'network-error', state(true, false))
    await open('/agents')
    expect(wrapper.text()).toContain(
      "Can't reach Alweice Hub. Is alweice-hub serve still running?",
    )
    const retry = wrapper.find('button')
    expect(retry.text()).toBe('Retry')
    await retry.trigger('click')
    await settle()
    expect(calls.filter((c) => c.path === '/api/auth/state')).toHaveLength(2)
    expect(wrapper.find('form').exists()).toBe(true)
  })

  it('treats a 5xx the same way', async () => {
    answer(
      'GET /api/auth/state',
      error(500, 'INTERNAL', 'Something went wrong; see logs/core.log.'),
    )
    await open('/login')
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(true)
  })

  it('when signing out fails to connect', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/auth/logout', 'network-error')
    await open('/agents')
    await wrapper.find('button').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(true)
  })
})

describe('version mismatch', () => {
  it('does not offer to sign in', async () => {
    answer('GET /api/auth/state', state(true, false, 2))
    await open('/login')
    expect(wrapper.text()).toContain(
      "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",
    )
    expect(wrapper.find('form').exists()).toBe(false)
  })
})
