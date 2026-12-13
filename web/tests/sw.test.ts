// The service worker (PRD-25), run against a fake worker scope: what a push shows, when it
// shows nothing, and where a click on a notice goes.
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  VIEWING_TIMEOUT_MS,
  onActivate,
  onInstall,
  onNotificationClick,
  onPush,
  type Channel,
  type ClickEventLike,
  type ExtendableEventLike,
  type NoticeOptions,
  type PushEventLike,
  type SwScope,
  type SwWindow,
} from '../src/sw/handlers'

/** The port a tab gets: `reply` answers the worker on its channel. */
type FakePort = { reply(data: unknown): void }

/** A tab: `answer` is what it replies when asked whether it views a conversation. */
function tab(
  visibilityState: DocumentVisibilityState,
  answer: ((session: string) => unknown) | 'silent' = 'silent',
) {
  return {
    visibilityState,
    postMessage: vi.fn((message: unknown, transfer?: unknown[]) => {
      const m = message as { type: string; session: string }
      if (m.type !== 'alweice-viewing?' || answer === 'silent') return
      ;(transfer![0] as FakePort).reply(answer(m.session))
    }),
    focus: vi.fn(async () => {}),
  } satisfies SwWindow
}

function scopeWith(tabs: SwWindow[]) {
  const claimed = Promise.resolve()
  return {
    clients: {
      matchAll: vi.fn(async () => tabs),
      openWindow: vi.fn(async () => null),
      claim: vi.fn(() => claimed),
    },
    registration: {
      showNotification: vi.fn(async (_title: string, _options: NoticeOptions) => {}),
    },
    skipWaiting: vi.fn(async () => {}),
    addEventListener: vi.fn(),
  }
}

/** A `MessageChannel` stand-in: what a tab replies on port2 arrives at port1. */
function fakeChannel(): Channel {
  const port1: Channel['port1'] = { onmessage: null, close: vi.fn() }
  const port2: FakePort = {
    reply(data) {
      port1.onmessage?.({ data } as MessageEvent)
    },
  }
  return { port1, port2: port2 as unknown as Transferable }
}

/** Runs a push with this content (`undefined`: no data at all) and waits for what it does. */
async function push(scope: ReturnType<typeof scopeWith>, content: unknown) {
  let done: Promise<unknown> | null = null
  const event: PushEventLike = {
    data:
      content === undefined
        ? null
        : {
            json: () => {
              if (typeof content === 'string') return JSON.parse(content)
              return content
            },
          },
    waitUntil: (p) => {
      done = p
    },
  }
  onPush(scope as unknown as SwScope, event, fakeChannel)
  if (done === null) throw new Error('waitUntil was not called')
  return done
}

async function click(scope: ReturnType<typeof scopeWith>, data: unknown) {
  let done: Promise<unknown> | null = null
  const close = vi.fn()
  const event: ClickEventLike = {
    notification: { data, close },
    waitUntil: (p) => {
      done = p
    },
  }
  onNotificationClick(scope as unknown as SwScope, event)
  if (done === null) throw new Error('waitUntil was not called')
  await done
  return close
}

const ICONS = { icon: '/icons/icon-192.png', badge: '/icons/badge-96.png' }
const done = { v: 1, kind: 'done', session: 'S1', title: 'Fix login bug' }

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('the service worker', () => {
  it('listens to these events only', async () => {
    const scope = scopeWith([])
    vi.stubGlobal('self', scope)
    vi.resetModules()
    await import('../src/sw/sw')
    const events = scope.addEventListener.mock.calls.map(([type]) => type)
    expect(events.sort()).toEqual(['activate', 'install', 'notificationclick', 'push'])
    expect(events).not.toContain('fetch')
    expect(events).not.toContain('message')
  })

  it('takes over at once', () => {
    const scope = scopeWith([])
    onInstall(scope as unknown as SwScope)
    expect(scope.skipWaiting).toHaveBeenCalledOnce()
    const waited: Promise<unknown>[] = []
    const event: ExtendableEventLike = { waitUntil: (p) => waited.push(p) }
    onActivate(scope as unknown as SwScope, event)
    expect(scope.clients.claim).toHaveBeenCalledOnce()
    expect(waited).toEqual([scope.clients.claim.mock.results[0]!.value])
    expect(waited[0]).toBe(scope.clients.claim.mock.results[0]!.value)
  })
})

describe('a push', () => {
  it('shows a done notice', async () => {
    const scope = scopeWith([])
    await push(scope, done)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
    expect(scope.registration.showNotification).toHaveBeenCalledWith('Fix login bug', {
      body: 'Done',
      ...ICONS,
      tag: 'session-S1',
      renotify: true,
      data: { session: 'S1' },
    })
  })

  it('shows each kind', async () => {
    for (const [kind, body] of [
      ['needs_you', 'Needs you'],
      ['failed', 'Failed'],
    ]) {
      const scope = scopeWith([])
      await push(scope, { ...done, kind })
      expect(scope.registration.showNotification).toHaveBeenCalledWith('Fix login bug', {
        body,
        ...ICONS,
        tag: 'session-S1',
        renotify: true,
        data: { session: 'S1' },
      })
    }
  })

  it('an untitled conversation', async () => {
    const scope = scopeWith([])
    await push(scope, { ...done, title: '' })
    expect(scope.registration.showNotification.mock.calls[0]![0]).toBe('New conversation')
  })

  it('shows the test notice', async () => {
    const viewer = tab('visible', () => ({ viewing: true }))
    const scope = scopeWith([viewer])
    await push(scope, { v: 1, kind: 'test', session: null, title: '' })
    expect(scope.registration.showNotification).toHaveBeenCalledWith('Alweice Hub', {
      body: 'Notifications are on for this device.',
      ...ICONS,
      tag: 'alweice-test',
      data: { session: null },
    })
    expect(scope.clients.matchAll).not.toHaveBeenCalled()
    expect(viewer.postMessage).not.toHaveBeenCalled()
  })

  it("shows something for what it can't read", async () => {
    const unreadable: unknown[] = [
      { ...done, v: 2 },
      { v: 1, session: 'S1', title: 'Fix login bug' },
      { ...done, kind: 'exploded' },
      { ...done, kind: 'toString' },
      { ...done, session: null },
      { ...done, title: 7 },
      'not json {',
      undefined,
      null,
      'just text',
    ]
    for (const content of unreadable) {
      const viewer = tab('visible', () => ({ viewing: true }))
      const scope = scopeWith([viewer])
      await push(scope, content)
      expect(scope.registration.showNotification, JSON.stringify(content)).toHaveBeenCalledWith(
        'Alweice Hub',
        {
          body: 'Something changed in Alweice Hub.',
          ...ICONS,
          tag: 'alweice-other',
          data: { session: null },
        },
      )
      expect(scope.clients.matchAll).not.toHaveBeenCalled()
    }
  })

  it('a tab viewing it stops the notice', async () => {
    const other = tab('visible', () => ({ viewing: false }))
    const viewer = tab('visible', (session) => ({ viewing: session === 'S1' }))
    const scope = scopeWith([other, viewer])
    await push(scope, done)
    expect(other.postMessage).toHaveBeenCalledOnce()
    expect(viewer.postMessage).toHaveBeenCalledOnce()
    expect(scope.registration.showNotification).not.toHaveBeenCalled()
  })

  it('hidden tabs are not asked', async () => {
    const shown = tab('visible', () => ({ viewing: false }))
    const hidden = tab('hidden', () => ({ viewing: true }))
    const scope = scopeWith([shown, hidden])
    await push(scope, done)
    expect(hidden.postMessage).not.toHaveBeenCalled()
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })

  it('a silent tab counts as not viewing', async () => {
    vi.useFakeTimers()
    const silent = tab('visible', 'silent')
    const slow = tab('visible', 'silent')
    const scope = scopeWith([silent, slow])
    const handled = push(scope, done)
    // Both are asked at once, not one after the other.
    await vi.advanceTimersByTimeAsync(0)
    expect(silent.postMessage).toHaveBeenCalledOnce()
    expect(slow.postMessage).toHaveBeenCalledOnce()
    await vi.advanceTimersByTimeAsync(VIEWING_TIMEOUT_MS - 1)
    expect(scope.registration.showNotification).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    await handled
    expect(VIEWING_TIMEOUT_MS).toBe(300)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })

  it('an answer that is not a yes counts as no', async () => {
    const odd = tab('visible', () => 'yes')
    const scope = scopeWith([odd])
    await push(scope, done)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })

  it('asks uncontrolled tabs too', async () => {
    const shown = tab('visible', () => ({ viewing: false }))
    const scope = scopeWith([shown])
    await push(scope, done)
    expect(scope.clients.matchAll).toHaveBeenCalledWith({
      type: 'window',
      includeUncontrolled: true,
    })
    const [message, transfer] = shown.postMessage.mock.calls[0]!
    expect(message).toEqual({ type: 'alweice-viewing?', session: 'S1' })
    expect(transfer).toHaveLength(1)
    expect(typeof (transfer![0] as FakePort).reply).toBe('function')
  })
})

describe('a click on a notice', () => {
  it('a click brings the first tab to S1', async () => {
    const first = tab('hidden')
    const second = tab('visible')
    const scope = scopeWith([first, second])
    const close = await click(scope, { session: 'S1' })
    expect(close).toHaveBeenCalledOnce()
    expect(scope.clients.matchAll).toHaveBeenCalledWith({
      type: 'window',
      includeUncontrolled: true,
    })
    expect(first.focus).toHaveBeenCalledOnce()
    expect(first.postMessage).toHaveBeenCalledExactlyOnceWith({
      type: 'alweice-open',
      session: 'S1',
    })
    expect(second.focus).not.toHaveBeenCalled()
    expect(second.postMessage).not.toHaveBeenCalled()
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
  })

  it('a click with no tab opens one', async () => {
    const scope = scopeWith([])
    const close = await click(scope, { session: 'S1' })
    expect(close).toHaveBeenCalledOnce()
    expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith(
      '/sessions/S1?from=notification',
    )
    // The id is the only part of the path, escaped.
    const odd = scopeWith([])
    await click(odd, { session: '../x?y#z' })
    expect(odd.clients.openWindow).toHaveBeenCalledWith(
      '/sessions/..%2Fx%3Fy%23z?from=notification',
    )
  })

  it('a click on a notice without a conversation', async () => {
    for (const data of [{ session: null }, null, { session: 5 }]) {
      const none = scopeWith([])
      await click(none, data)
      expect(none.clients.openWindow).toHaveBeenCalledExactlyOnceWith('/')

      const first = tab('visible')
      const second = tab('visible')
      const some = scopeWith([first, second])
      await click(some, data)
      expect(first.focus).toHaveBeenCalledOnce()
      expect(first.postMessage).not.toHaveBeenCalled()
      expect(second.focus).not.toHaveBeenCalled()
      expect(some.clients.openWindow).not.toHaveBeenCalled()
    }
  })
})
