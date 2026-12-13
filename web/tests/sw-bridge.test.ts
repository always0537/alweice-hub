// The page's side of the service worker (PRD-25): registering it, answering whether this tab is
// looking at a conversation, going where a clicked notice says, and closing a conversation's
// notices once it opens. jsdom has no service workers: a fake container stands in.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { effectScope, nextTick, type EffectScope } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import App from '../src/App.vue'
import type { Session } from '../src/api'
import { lockNow, lockState } from '../src/lock'
import { makeRouter } from '../src/router'
import { startSeenReporter } from '../src/sessions'
import { registerServiceWorker, registration, startSwBridge } from '../src/swBridge'
import {
  answer,
  calls,
  lastSocket,
  open,
  router as appRouter,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

/** This address's own worker, as `event.source` gives it. */
const OWN = { scriptURL: `${location.origin}/sw.js` }

type Listener = (e: unknown) => void

/** A stand-in for `navigator.serviceWorker`; `send` plays the worker posting to the page. */
function fakeContainer(register: () => Promise<unknown>) {
  const listeners = new Set<Listener>()
  let started = false
  const queued: unknown[] = []
  const deliver = (e: unknown) => listeners.forEach((l) => l(e))
  return {
    register: vi.fn(register),
    addEventListener: vi.fn((type: string, l: Listener) => {
      if (type === 'message') listeners.add(l)
    }),
    removeEventListener: vi.fn((type: string, l: Listener) => {
      if (type === 'message') listeners.delete(l)
    }),
    // As in browsers: messages wait until this is called.
    startMessages: vi.fn(() => {
      started = true
      queued.splice(0).forEach(deliver)
    }),
    /** Posts `data` to the page; the answer on the port, if any, is returned. */
    send(data: unknown, source: unknown = OWN) {
      const port = { postMessage: vi.fn() }
      const e = { data, source, ports: [port] }
      if (started) deliver(e)
      else queued.push(e)
      return port.postMessage
    },
  }
}

type Container = ReturnType<typeof fakeContainer>

function fakeRegistration(notices: Record<string, { close: () => void }[]> = {}) {
  return {
    getNotifications: vi.fn(async ({ tag }: { tag: string }) => notices[tag] ?? []),
  }
}

function install(container: Container | undefined) {
  if (container === undefined) {
    delete (navigator as { serviceWorker?: unknown }).serviceWorker
  } else {
    Object.defineProperty(navigator, 'serviceWorker', { value: container, configurable: true })
  }
}

let scope: EffectScope | null = null
/** Runs in a scope that ends with the test, so nothing is left listening. */
const scoped = (fn: () => void) => {
  scope ??= effectScope()
  scope.run(fn)
}

beforeEach(() => {
  vi.stubGlobal('isSecureContext', true)
  // No registration left over from an earlier test.
  install(undefined)
  registerServiceWorker()
})

afterEach(() => {
  scope?.stop()
  scope = null
  install(undefined)
  lockState.locked = false
})

/** A router of its own, on `path`, for the tests that mount nothing. */
async function routerOn(path: string): Promise<Router> {
  const r = makeRouter(createMemoryHistory())
  await r.push(path)
  return r
}

describe('registering', () => {
  it('registers on a secure page', async () => {
    const reg = fakeRegistration()
    const sw = fakeContainer(async () => reg)
    install(sw)
    registerServiceWorker()
    expect(sw.register).toHaveBeenCalledExactlyOnceWith('/sw.js', { scope: '/' })
    expect(await registration()).toBe(reg)
  })

  it('quietly does without', async () => {
    // Not a secure address.
    vi.stubGlobal('isSecureContext', false)
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    expect(sw.register).not.toHaveBeenCalled()
    expect(await registration()).toBe(null)

    // No service workers at all.
    vi.stubGlobal('isSecureContext', true)
    install(undefined)
    expect(() => registerServiceWorker()).not.toThrow()
    expect(await registration()).toBe(null)

    // No /sw.js (a dev server).
    const failing = fakeContainer(async () => {
      throw new TypeError('Failed to register a ServiceWorker')
    })
    install(failing)
    registerServiceWorker()
    expect(failing.register).toHaveBeenCalledOnce()
    expect(await registration()).toBe(null)
    // And starting the bridge there shows nothing either.
    const r = await routerOn('/')
    expect(() => scoped(() => startSwBridge(r))).not.toThrow()
    await nextTick()
    expect(document.body.textContent).toBe('')
  })
})

describe('whether this tab views a conversation', () => {
  /** On `path`, in front, with the reporter that keeps `openId`. */
  async function bridgeOn(path: string) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const r = await routerOn(path)
    scoped(() => {
      startSeenReporter(r)
      startSwBridge(r)
    })
    return { sw, r }
  }

  it('answers whether it views the conversation', async () => {
    const { sw, r } = await bridgeOn('/sessions/S1')
    expect(sw.startMessages).toHaveBeenCalledOnce()
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: true,
    })
    await r.push('/sessions/S2')
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: false,
    })
    await r.push('/')
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: false,
    })
  })

  it('a locked tab is not viewing', async () => {
    const { sw } = await bridgeOn('/sessions/S1')
    lockState.locked = true
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: false,
    })
  })

  it('ignores messages not from its worker', async () => {
    const { sw, r } = await bridgeOn('/sessions/S1')
    const push = vi.spyOn(r, 'push')
    const strangers: unknown[] = [
      null,
      {},
      { scriptURL: `${location.origin}/other.js` },
      { scriptURL: 'https://elsewhere.example/sw.js' },
      { scriptURL: 'not a url' },
    ]
    for (const source of strangers) {
      expect(sw.send({ type: 'alweice-viewing?', session: 'S1' }, source)).not.toHaveBeenCalled()
      sw.send({ type: 'alweice-open', session: 'S2' }, source)
    }
    // Nor other kinds of message from its own worker.
    expect(sw.send({ type: 'viewing?', session: 'S1' })).not.toHaveBeenCalled()
    expect(sw.send({ type: 'alweice-viewing?', session: 5 })).not.toHaveBeenCalled()
    sw.send('alweice-open')
    await nextTick()
    expect(push).not.toHaveBeenCalled()
    expect(r.currentRoute.value.fullPath).toBe('/sessions/S1')
  })
})

describe('opening from a notice', () => {
  const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }
  const listed = (sessions: Session[]) => ({
    status: 200,
    body: { sessions, seq: 0, run: 'R' },
  })
  const gone = () => wrapper.find('[data-test=conversation-gone]')

  /** Signed in with these sessions on `path`, the bridge started on the app's router. */
  async function appOn(path: string, sessions: Session[]) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', listed(sessions))
    answer('GET /api/sessions/S1/items', 'pending')
    answer('GET /api/sessions/S2/items', 'pending')
    await open(path)
    scoped(() => startSwBridge(appRouter))
    await settle()
    return sw
  }

  it('opens the conversation', async () => {
    const sw = await appOn('/sessions/S1', [sessionOf('S1'), sessionOf('S2')])
    const push = vi.spyOn(appRouter, 'push')
    const replace = vi.spyOn(appRouter, 'replace')
    sw.send({ type: 'alweice-open', session: 'S2' })
    await settle()
    expect(push).toHaveBeenCalledExactlyOnceWith('/sessions/S2?from=notification')
    expect(replace).toHaveBeenCalledOnce()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S2')
    expect(wrapper.find('[data-test=conversation]').exists()).toBe(true)
  })

  it('a gone conversation goes home with a note', async () => {
    await appOn('/sessions/GONE?from=notification', [sessionOf('S1')])
    expect(appRouter.currentRoute.value.fullPath).toBe('/')
    expect(gone().text()).toBe('That conversation no longer exists.')
    // Gone once the address moves on.
    await appRouter.push('/sessions/S1')
    await settle()
    expect(gone().exists()).toBe(false)
  })

  it('a gone conversation goes home with a note, the bridge started before the app', async () => {
    // As main.ts does: the bridge's watch is made before App's.
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', listed([sessionOf('S1')]))
    const r = await routerOn('/')
    scoped(() => startSwBridge(r))
    const app = mount(App, { global: { plugins: [r] }, attachTo: document.body })
    try {
      for (let i = 0; i < 5; i++) await flushPromises()
      sw.send({ type: 'alweice-open', session: 'GONE' })
      for (let i = 0; i < 5; i++) await flushPromises()
      expect(r.currentRoute.value.fullPath).toBe('/')
      expect(app.get('[data-test=conversation-gone]').text()).toBe(
        'That conversation no longer exists.',
      )
      await r.push('/sessions/S1')
      await r.push('/')
      await flushPromises()
      expect(app.find('[data-test=conversation-gone]').exists()).toBe(false)
    } finally {
      app.unmount()
    }
  })

  it('a conversation the tab has not heard of yet is read again, not gone', async () => {
    // The tab's list is from before S3 started (its events were cut off in the background).
    const sw = await appOn('/sessions/S1', [sessionOf('S1')])
    answer('GET /api/sessions', listed([sessionOf('S3'), sessionOf('S1')]))
    answer('GET /api/sessions/S3/items', 'pending')
    const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/sessions')
    const before = reads().length
    sw.send({ type: 'alweice-open', session: 'S3' })
    await settle()
    expect(reads().length).toBe(before + 1)
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S3')
    expect(gone().exists()).toBe(false)
  })

  it('waits for the list', async () => {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    let give!: (r: { status: number; body: unknown }) => void
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', { later: new Promise((resolve) => (give = resolve)) })
    answer('GET /api/sessions/S1/items', 'pending')
    await open('/sessions/S1?from=notification')
    scoped(() => startSwBridge(appRouter))
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1?from=notification')
    give(listed([sessionOf('S1')]))
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
  })

  it('locked: lands on it after unlocking', async () => {
    const sw = await appOn('/sessions/S1', [sessionOf('S1'), sessionOf('S2')])
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
    await settle()
    lockNow()
    await settle()
    sw.send({ type: 'alweice-open', session: 'S2' })
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S2?from=notification')
    expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)

    answer('GET /api/sessions', listed([sessionOf('S1'), sessionOf('S2')]))
    answer('POST /api/unlock', { status: 204 })
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
    expect(lockState.locked).toBe(false)
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S2')
    expect(wrapper.find('[data-test=conversation]').exists()).toBe(true)
    expect(gone().exists()).toBe(false)
  })
})

describe('closing notices', () => {
  it('closes its notices when the conversation opens', async () => {
    const mine = [{ close: vi.fn() }, { close: vi.fn() }]
    const reg = fakeRegistration({ 'session-S1': mine })
    install(fakeContainer(async () => reg))
    registerServiceWorker()
    const r = await routerOn('/')
    scoped(() => {
      startSeenReporter(r)
      startSwBridge(r)
    })
    await flushPromises()
    // openId is null on /.
    expect(reg.getNotifications).not.toHaveBeenCalled()

    await r.push('/sessions/S1')
    await vi.waitFor(() => expect(mine[1]!.close).toHaveBeenCalledOnce())
    expect(reg.getNotifications).toHaveBeenCalledExactlyOnceWith({ tag: 'session-S1' })
    expect(mine[0]!.close).toHaveBeenCalledOnce()

    await r.push('/')
    await flushPromises()
    expect(reg.getNotifications).toHaveBeenCalledOnce()
  })
})
