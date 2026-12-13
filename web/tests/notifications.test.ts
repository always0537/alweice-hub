// Notifications on this device (PRD-25, notifications.ts): its status, turning on and off, and
// connecting again after signing in. The browser's side (Notification, PushManager, the service
// worker's registration, the user agent) is a stand-in each test sets up.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { watch } from 'vue'
import { lockState, withSystemDialog } from '../src/lock'
import {
  connectAgain,
  noteListAsked,
  notificationState,
  refresh,
  STORAGE_KEY,
  turnOff,
  turnOn,
} from '../src/notifications'
import { session } from '../src/session'
import { fromBase64url } from '../src/base64url'
import { answer, calls, error, later, useFakeCore } from './harness'

const fake = vi.hoisted(() => ({ reg: null as unknown }))
vi.mock('../src/swBridge', () => ({ registration: () => Promise.resolve(fake.reg) }))
vi.mock('../src/lock', async (original) => {
  const lock = await original<typeof import('../src/lock')>()
  return { ...lock, withSystemDialog: vi.fn(lock.withSystemDialog) }
})

useFakeCore()

const KEY = 'BPx2kq4nBk3n8Zl0dQ'
/** The key of a core whose key was made again (reinstalled with its data folder removed). */
const OTHER_KEY = 'BOther4nBk3n8Zl0dQ'
const IPHONE =
  'Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1'
const IPAD =
  'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Safari/605.1.15'

/** What the browser answers the permission question with, and what it has now. */
let permission: NotificationPermission
let answerWith: NotificationPermission
/** The browser's subscription; `null` when it has none. */
let browserSub: FakeSub | null
/** Each step, in order, with the number of API calls made by then. */
let steps: { step: string; calls: number }[]

class FakeSub {
  unsubscribe = vi.fn(async () => {
    if (browserSub === this) browserSub = null
    return true
  })
  readonly options: { applicationServerKey: ArrayBuffer | null }
  /** `key`: what it was made with; `null` when the browser does not say. */
  constructor(
    readonly endpoint: string,
    key: Uint8Array<ArrayBuffer> | null = fromBase64url(KEY),
  ) {
    this.options = { applicationServerKey: key === null ? null : key.slice().buffer }
  }
  toJSON() {
    return { endpoint: this.endpoint, expirationTime: null, keys: { p256dh: 'P', auth: 'A' } }
  }
}

const requestPermission = vi.fn(async () => {
  steps.push({ step: 'permission', calls: calls.length })
  permission = answerWith
  return permission
})
const pushManager = {
  getSubscription: vi.fn(async () => browserSub),
  subscribe: vi.fn(async (options: PushSubscriptionOptionsInit) => {
    steps.push({ step: 'subscribe', calls: calls.length })
    browserSub = new FakeSub(
      `https://push.example/${pushManager.subscribe.mock.calls.length}`,
      options.applicationServerKey as Uint8Array<ArrayBuffer>,
    )
    return browserSub
  }),
}

/** Sets a navigator property for this test only. */
function setNavigator(name: string, value: unknown) {
  Object.defineProperty(navigator, name, { value, configurable: true })
}

beforeEach(() => {
  permission = 'default'
  answerWith = 'granted'
  browserSub = null
  steps = []
  requestPermission.mockClear()
  pushManager.getSubscription.mockClear()
  pushManager.subscribe.mockClear()
  vi.mocked(withSystemDialog).mockClear()
  fake.reg = { pushManager }
  vi.stubGlobal('isSecureContext', true)
  vi.stubGlobal('PushManager', class {})
  vi.stubGlobal('Notification', {
    get permission() {
      return permission
    },
    requestPermission,
  })
  setNavigator('serviceWorker', {})
  answer('GET /api/push/key', { status: 200, body: { publicKey: KEY } })
  answer('PUT /api/push/subscription', { status: 204 })
  answer('DELETE /api/push/subscription', { status: 204 })
})

afterEach(() => {
  for (const name of ['serviceWorker', 'userAgent', 'maxTouchPoints', 'standalone']) {
    delete (navigator as unknown as Record<string, unknown>)[name]
  }
})

const pushCalls = () => calls.filter((c) => c.path.startsWith('/api/push/'))
const callsTo = (method: string, path: string) =>
  calls.filter((c) => c.method === method && c.path === path)
const bodyOf = (call: { body?: string }) => JSON.parse(call.body!)

async function statusAfter(serverSaysOn: boolean) {
  await refresh(serverSaysOn)
  return notificationState.status
}

describe('status', () => {
  it('needs an https address first', async () => {
    vi.stubGlobal('isSecureContext', false)
    setNavigator('userAgent', IPHONE)
    expect(await statusAfter(false)).toBe('needs_https')
  })

  it('iPhone outside the home screen', async () => {
    setNavigator('userAgent', IPHONE)
    expect(await statusAfter(false)).toBe('ios_home_screen')
    // An iPad: a Mac's name with a touch screen.
    setNavigator('userAgent', IPAD)
    setNavigator('maxTouchPoints', 5)
    expect(await statusAfter(false)).toBe('ios_home_screen')
    // A Mac has no touch screen.
    setNavigator('maxTouchPoints', 0)
    expect(await statusAfter(false)).toBe('off')
    // Opened from the Home Screen, either way.
    setNavigator('userAgent', IPHONE)
    setNavigator('standalone', true)
    expect(await statusAfter(false)).toBe('off')
    setNavigator('standalone', undefined)
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query === '(display-mode: standalone)',
    }))
    expect(await statusAfter(false)).toBe('off')
  })

  it('unsupported', async () => {
    fake.reg = null
    expect(await statusAfter(false)).toBe('unsupported')
    fake.reg = { pushManager }
    vi.stubGlobal('PushManager', undefined)
    expect(await statusAfter(false)).toBe('unsupported')
    vi.stubGlobal('PushManager', class {})
    vi.stubGlobal('Notification', undefined)
    expect(await statusAfter(false)).toBe('unsupported')
    vi.stubGlobal('Notification', { permission: 'default', requestPermission })
    delete (navigator as unknown as Record<string, unknown>).serviceWorker
    expect(await statusAfter(false)).toBe('unsupported')
  })

  it('blocked, or stopped when it was on', async () => {
    permission = 'denied'
    expect(await statusAfter(false)).toBe('blocked')
    localStorage.setItem(STORAGE_KEY, 'on')
    expect(await statusAfter(false)).toBe('stopped')
  })

  it('on', async () => {
    permission = 'granted'
    browserSub = new FakeSub('https://push.example/1')
    expect(await statusAfter(true)).toBe('on')
  })

  it('stopped', async () => {
    localStorage.setItem(STORAGE_KEY, 'on')
    permission = 'granted'
    // No subscription in the browser.
    expect(await statusAfter(false)).toBe('stopped')
    // The permission back to "ask".
    permission = 'default'
    browserSub = new FakeSub('https://push.example/1')
    expect(await statusAfter(false)).toBe('stopped')
  })

  it('stopped after the push service dropped it', async () => {
    session.signedIn = true
    localStorage.setItem(STORAGE_KEY, 'on')
    permission = 'granted'
    browserSub = new FakeSub('https://push.example/1')
    answer(
      'PUT /api/push/subscription',
      error(400, 'PUSH_SUBSCRIPTION_GONE', 'The browser\'s subscription is no longer valid.'),
    )
    await connectAgain()
    expect(await statusAfter(false)).toBe('stopped')
    expect(await statusAfter(false)).toBe('stopped')
  })

  it('off', async () => {
    expect(await statusAfter(false)).toBe('off')
    permission = 'granted'
    expect(await statusAfter(false)).toBe('off')
  })

  it('fetches the key ahead', async () => {
    await refresh(false)
    expect(callsTo('GET', '/api/push/key')).toHaveLength(1)
    await refresh(false)
    await turnOn()
    // Read once, and used to turn on.
    expect(callsTo('GET', '/api/push/key')).toHaveLength(1)
    expect(pushManager.subscribe.mock.calls[0]![0].applicationServerKey).toEqual(
      fromBase64url(KEY),
    )
  })

  it('fetches the key when it could turn on again after stopping', async () => {
    localStorage.setItem(STORAGE_KEY, 'on')
    expect(await statusAfter(false)).toBe('stopped')
    expect(callsTo('GET', '/api/push/key')).toHaveLength(1)
  })

  it('asks the core nothing when it cannot turn on', async () => {
    vi.stubGlobal('isSecureContext', false)
    await refresh(false)
    vi.stubGlobal('isSecureContext', true)
    setNavigator('userAgent', IPHONE)
    await refresh(false)
    delete (navigator as unknown as Record<string, unknown>).userAgent
    fake.reg = null
    await refresh(false)
    fake.reg = { pushManager }
    permission = 'denied'
    await refresh(false)
    localStorage.setItem(STORAGE_KEY, 'on')
    expect(await statusAfter(false)).toBe('stopped')
    expect(calls).toEqual([])
  })
})

describe('turning on', () => {
  it('turns on', async () => {
    await refresh(false)
    const put = later()
    answer('PUT /api/push/subscription', put.reply)
    const done = turnOn()
    expect(notificationState.busy).toBe('on')
    await flushPromises()
    // Asked inside withSystemDialog, so that a phone does not lock meanwhile.
    expect(withSystemDialog).toHaveBeenCalledTimes(1)
    expect(requestPermission).toHaveBeenCalledTimes(1)
    expect(pushManager.subscribe).toHaveBeenCalledWith({
      userVisibleOnly: true,
      applicationServerKey: fromBase64url(KEY),
    })
    // Nothing asked of the core between the question and the subscription.
    expect(steps.map((s) => s.step)).toEqual(['permission', 'subscribe'])
    expect(steps[0]!.calls).toBe(steps[1]!.calls)
    // Remembered before the core is told.
    expect(localStorage.getItem(STORAGE_KEY)).toBe('on')
    const [sent] = callsTo('PUT', '/api/push/subscription')
    expect(bodyOf(sent!)).toEqual({
      endpoint: 'https://push.example/1',
      expirationTime: null,
      keys: { p256dh: 'P', auth: 'A' },
      test: true,
    })
    expect(notificationState.busy).toBe('on')
    put.give({ status: 204 })
    await done
    expect(notificationState).toEqual({ status: 'on', busy: null, error: null })
  })

  it('turning on when the browser says no', async () => {
    await refresh(false)
    answerWith = 'denied'
    await turnOn()
    expect(notificationState.status).toBe('blocked')
    expect(notificationState.busy).toBeNull()
    expect(pushManager.subscribe).not.toHaveBeenCalled()
    expect(callsTo('PUT', '/api/push/subscription')).toEqual([])
  })

  it('goes back as it was when the question closes without an answer', async () => {
    await refresh(false)
    answerWith = 'default'
    await turnOn()
    expect(notificationState).toEqual({ status: 'off', busy: null, error: null })
    expect(pushManager.subscribe).not.toHaveBeenCalled()
  })

  it('the browser can\'t subscribe', async () => {
    await refresh(false)
    pushManager.subscribe.mockRejectedValueOnce(new DOMException('no', 'AbortError'))
    await turnOn()
    expect(notificationState.error).toBe(
      "Couldn't turn on notifications: the browser couldn't subscribe. Try again.",
    )
    expect(notificationState.busy).toBeNull()
    expect(callsTo('PUT', '/api/push/subscription')).toEqual([])
    // It can be pressed again.
    await turnOn()
    expect(notificationState).toEqual({ status: 'on', busy: null, error: null })
  })

  it('the Hub can\'t be reached', async () => {
    await refresh(false)
    answer('PUT /api/push/subscription', 'network-error')
    await turnOn()
    expect(notificationState.error).toBe(
      "Couldn't turn on notifications: can't reach the Hub. Try again.",
    )
    expect(notificationState.busy).toBeNull()
    expect(browserSub).not.toBeNull()
    expect(browserSub!.unsubscribe).not.toHaveBeenCalled()
    // Quiet: the app does not go to "Can't reach".
    expect(session.phase).not.toBe('unreachable')
  })

  it('shows a fixed reason for each failure', async () => {
    await refresh(false)
    const cases = [
      [error(502, 'PUSH_SEND_FAILED', "Couldn't reach the push service."), "can't reach the push service"],
      [
        error(400, 'PUSH_SERVICE_UNKNOWN', "This browser's push service isn't supported."),
        "this browser's push service isn't supported",
      ],
      [
        error(400, 'PUSH_SUBSCRIPTION_GONE', "The browser's subscription is no longer valid."),
        "the browser's subscription is no longer valid",
      ],
      [error(400, 'BAD_REQUEST', "That isn't a push subscription."), "the browser couldn't subscribe"],
    ] as const
    for (const [reply, reason] of cases) {
      answer('PUT /api/push/subscription', reply)
      await turnOn()
      expect(notificationState.error).toBe(`Couldn't turn on notifications: ${reason}. Try again.`)
      expect(notificationState.busy).toBeNull()
    }
  })

  it('a failed test leaves nothing on', async () => {
    for (const deleted of [{ status: 204 }, 'network-error', { status: 500 }] as const) {
      localStorage.clear()
      calls.length = 0
      await refresh(false)
      answer(
        'PUT /api/push/subscription',
        error(502, 'PUSH_SEND_FAILED', "Couldn't reach the push service."),
      )
      answer('DELETE /api/push/subscription', deleted)
      await turnOn()
      const put = calls.findIndex((c) => c.method === 'PUT' && c.path === '/api/push/subscription')
      const del = calls.findIndex((c) => c.method === 'DELETE' && c.path === '/api/push/subscription')
      expect(put).toBeGreaterThanOrEqual(0)
      expect(del).toBeGreaterThan(put)
      expect(localStorage.getItem(STORAGE_KEY)).toBeNull()
      expect(browserSub).not.toBeNull()
      expect(browserSub!.unsubscribe).not.toHaveBeenCalled()
      // Whatever the DELETE answered, only the fixed reason is shown.
      expect(notificationState).toEqual({
        status: 'off',
        busy: null,
        error: "Couldn't turn on notifications: can't reach the push service. Try again.",
      })
      expect(session.phase).not.toBe('unreachable')
    }
  })

  it('a gone subscription is replaced', async () => {
    await refresh(false)
    answer(
      'PUT /api/push/subscription',
      error(400, 'PUSH_SUBSCRIPTION_GONE', "The browser's subscription is no longer valid."),
      { status: 204 },
    )
    await turnOn()
    const old = browserSub!
    expect(old).not.toBeNull()
    pushManager.subscribe.mockClear()
    await turnOn()
    expect(old.unsubscribe).toHaveBeenCalledTimes(1)
    expect(old.unsubscribe.mock.invocationCallOrder[0]).toBeLessThan(
      pushManager.subscribe.mock.invocationCallOrder[0]!,
    )
    expect(callsTo('PUT', '/api/push/subscription')).toHaveLength(2)
    expect(notificationState.status).toBe('on')
  })

  it('keeps a subscription that is not gone', async () => {
    await refresh(false)
    answer('PUT /api/push/subscription', 'network-error', { status: 204 })
    await turnOn()
    const sub = browserSub!
    await turnOn()
    expect(sub.unsubscribe).not.toHaveBeenCalled()
  })

  it('a subscription made with an old key is replaced', async () => {
    await refresh(false)
    const old = new FakeSub('https://push.example/old', fromBase64url(OTHER_KEY))
    browserSub = old
    await turnOn()
    expect(old.unsubscribe).toHaveBeenCalledTimes(1)
    expect(old.unsubscribe.mock.invocationCallOrder[0]).toBeLessThan(
      pushManager.subscribe.mock.invocationCallOrder[0]!,
    )
    const [sent] = callsTo('PUT', '/api/push/subscription')
    expect(bodyOf(sent!).endpoint).toBe('https://push.example/1')
    expect(notificationState.status).toBe('on')
  })

  it('keeps a subscription that does not say its key', async () => {
    await refresh(false)
    const kept = new FakeSub('https://push.example/kept', null)
    browserSub = kept
    await turnOn()
    expect(kept.unsubscribe).not.toHaveBeenCalled()
  })

  it('no key, no question', async () => {
    answer('GET /api/push/key', 'network-error')
    await refresh(false)
    expect(callsTo('GET', '/api/push/key')).toHaveLength(1)
    await turnOn()
    // Asked again before the question; still nothing.
    expect(callsTo('GET', '/api/push/key')).toHaveLength(2)
    expect(requestPermission).not.toHaveBeenCalled()
    expect(notificationState.error).toBe(
      "Couldn't turn on notifications: can't reach the Hub. Try again.",
    )
    expect(notificationState.busy).toBeNull()
    // Read before the question when it answers.
    answer('GET /api/push/key', { status: 200, body: { publicKey: KEY } })
    await turnOn()
    expect(callsTo('GET', '/api/push/key')).toHaveLength(3)
    expect(steps[0]!.calls).toBeGreaterThan(calls.indexOf(callsTo('GET', '/api/push/key')[2]!))
    expect(notificationState.status).toBe('on')
  })
})

describe('turning off', () => {
  async function turnedOn() {
    await refresh(false)
    await turnOn()
    expect(notificationState.status).toBe('on')
  }

  it('turns off', async () => {
    await turnedOn()
    const sub = browserSub!
    const del = later()
    answer('DELETE /api/push/subscription', del.reply)
    const done = turnOff()
    expect(notificationState.busy).toBe('off')
    await flushPromises()
    expect(callsTo('DELETE', '/api/push/subscription')).toHaveLength(1)
    expect(localStorage.getItem(STORAGE_KEY)).toBe('on')
    expect(sub.unsubscribe).not.toHaveBeenCalled()
    del.give({ status: 204 })
    await done
    expect(localStorage.getItem(STORAGE_KEY)).toBeNull()
    expect(sub.unsubscribe).toHaveBeenCalledTimes(1)
    expect(notificationState).toEqual({ status: 'off', busy: null, error: null })
  })

  it('turned off even if the browser keeps it', async () => {
    await turnedOn()
    browserSub!.unsubscribe.mockRejectedValueOnce(new Error('no'))
    await turnOff()
    expect(localStorage.getItem(STORAGE_KEY)).toBeNull()
    expect(notificationState).toEqual({ status: 'off', busy: null, error: null })
  })

  it('turning off fails', async () => {
    await turnedOn()
    const sub = browserSub!
    for (const reply of ['network-error', { status: 500 }, error(400, 'X', 'x')] as const) {
      answer('DELETE /api/push/subscription', reply)
      await turnOff()
      expect(notificationState).toEqual({
        status: 'on',
        busy: null,
        error: "Couldn't turn off notifications. Try again.",
      })
      expect(localStorage.getItem(STORAGE_KEY)).toBe('on')
      expect(sub.unsubscribe).not.toHaveBeenCalled()
    }
    expect(session.phase).not.toBe('unreachable')
  })
})

describe('connecting again', () => {
  function turnedOnBefore() {
    session.signedIn = true
    localStorage.setItem(STORAGE_KEY, 'on')
    permission = 'granted'
    browserSub = new FakeSub('https://push.example/kept')
  }

  it('connects again after signing in', async () => {
    turnedOnBefore()
    await connectAgain()
    const sent = callsTo('PUT', '/api/push/subscription')
    expect(sent).toHaveLength(1)
    expect(bodyOf(sent[0]!)).toEqual({
      endpoint: 'https://push.example/kept',
      expirationTime: null,
      keys: { p256dh: 'P', auth: 'A' },
      test: false,
    })
    expect(notificationState.status).toBe('on')
    expect(requestPermission).not.toHaveBeenCalled()
  })

  it('does not connect when it shouldn\'t', async () => {
    const without: (() => void)[] = [
      () => localStorage.removeItem(STORAGE_KEY),
      () => (browserSub = null),
      () => (permission = 'default'),
      () => (permission = 'denied'),
      () => (lockState.locked = true),
      () => (session.signedIn = false),
      () => vi.stubGlobal('isSecureContext', undefined),
    ]
    for (const change of without) {
      turnedOnBefore()
      lockState.locked = false
      vi.stubGlobal('isSecureContext', true)
      change()
      await connectAgain()
    }
    expect(pushCalls()).toEqual([])
  })

  it('a gone subscription stops', async () => {
    turnedOnBefore()
    answer(
      'PUT /api/push/subscription',
      error(400, 'PUSH_SUBSCRIPTION_GONE', "The browser's subscription is no longer valid."),
    )
    await connectAgain()
    expect(notificationState).toEqual({ status: 'stopped', busy: null, error: null })
    expect(await statusAfter(false)).toBe('stopped')
  })

  it('other failures are quiet', async () => {
    turnedOnBefore()
    for (const reply of ['network-error', { status: 500 }, error(400, 'BAD_REQUEST', 'x')] as const) {
      answer('PUT /api/push/subscription', reply)
      await connectAgain()
      expect(notificationState).toEqual({ status: 'off', busy: null, error: null })
    }
    expect(session.phase).not.toBe('unreachable')
    // Tried again the next time.
    answer('PUT /api/push/subscription', { status: 204 })
    await connectAgain()
    expect(callsTo('PUT', '/api/push/subscription')).toHaveLength(4)
    expect(notificationState.status).toBe('on')
  })

  it('a subscription made with an old key stops', async () => {
    turnedOnBefore()
    const old = new FakeSub('https://push.example/old', fromBase64url(OTHER_KEY))
    browserSub = old
    await connectAgain()
    expect(callsTo('GET', '/api/push/key')).toHaveLength(1)
    expect(old.unsubscribe).toHaveBeenCalledTimes(1)
    expect(callsTo('PUT', '/api/push/subscription')).toEqual([])
    expect(notificationState).toEqual({ status: 'stopped', busy: null, error: null })
    // No subscription left in the browser: still stopped.
    expect(await statusAfter(false)).toBe('stopped')
  })

  it('connects a subscription that does not say its key', async () => {
    turnedOnBefore()
    browserSub = new FakeSub('https://push.example/kept', null)
    await connectAgain()
    expect(callsTo('PUT', '/api/push/subscription')).toHaveLength(1)
    expect(notificationState.status).toBe('on')
  })

  it('no key, no connecting', async () => {
    turnedOnBefore()
    answer('GET /api/push/key', 'network-error', { status: 200, body: { publicKey: KEY } })
    await connectAgain()
    expect(callsTo('PUT', '/api/push/subscription')).toEqual([])
    expect(browserSub!.unsubscribe).not.toHaveBeenCalled()
    expect(notificationState).toEqual({ status: 'off', busy: null, error: null })
    expect(session.phase).not.toBe('unreachable')
    // Tried again the next time.
    await connectAgain()
    expect(callsTo('PUT', '/api/push/subscription')).toHaveLength(1)
    expect(notificationState.status).toBe('on')
  })

  it('a list read before connecting does not turn it off', async () => {
    turnedOnBefore()
    // The list is asked for, then connecting again goes through before it arrives.
    noteListAsked()
    await connectAgain()
    expect(notificationState.status).toBe('on')
    expect(await statusAfter(false)).toBe('on')
    // A list asked for before connecting again started counts the same.
    noteListAsked()
    await connectAgain()
    expect(await statusAfter(false)).toBe('on')
  })

  it('a list read after connecting is believed', async () => {
    turnedOnBefore()
    await connectAgain()
    expect(notificationState.status).toBe('on')
    // Later the core marked it gone; a list asked for now says off. Remembered as on with the
    // browser's subscription still there and no gone answer to connecting: off by the status order.
    noteListAsked()
    expect(await statusAfter(false)).toBe('off')
    // Not remembered as on: off too.
    localStorage.removeItem(STORAGE_KEY)
    expect(await statusAfter(false)).toBe('off')
    // The browser lost its subscription meanwhile, remembered as on: stopped.
    localStorage.setItem(STORAGE_KEY, 'on')
    browserSub = null
    expect(await statusAfter(false)).toBe('stopped')
    // And a list that says on is still on.
    browserSub = new FakeSub('https://push.example/kept')
    noteListAsked()
    expect(await statusAfter(true)).toBe('on')
  })

  it('refresh waits for connecting again', async () => {
    turnedOnBefore()
    const put = later()
    answer('PUT /api/push/subscription', put.reply)
    const connected = connectAgain()
    // Every status set from here on.
    const seen: string[] = []
    const stop = watch(() => notificationState.status, (s) => seen.push(s), { flush: 'sync' })
    let refreshed = false
    const done = refresh(false).then(() => (refreshed = true))
    await flushPromises()
    expect(refreshed).toBe(false)
    put.give({ status: 204 })
    await Promise.all([connected, done])
    stop()
    expect(notificationState.status).toBe('on')
    expect(seen).toEqual(['on'])
  })
})
