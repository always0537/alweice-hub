// The page's own lock (PRD-27): the clock, what counts as use, reporting use, the other tabs, and
// phones leaving the page. lock.ts is driven directly here, on a fake clock; the lock screen is
// lock-screen.test.ts.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { effectScope, type EffectScope } from 'vue'
import { API_VERSION, listSessions, type AuthState } from '../src/api'
import { startEvents } from '../src/events'
import {
  CHANNEL,
  lockNow,
  lockState,
  markUnlocked,
  onBeforeLock,
  startLockWatch,
  withSystemDialog,
  type LockMessage,
} from '../src/lock'
import { session } from '../src/session'
import { loadState } from '../src/state'
import {
  answer,
  calls,
  DEVICE,
  FakeBroadcastChannel,
  lastSocket,
  setTouchPrimary,
  state,
  useFakeCore,
} from './harness'

useFakeCore()

let scope: EffectScope | null = null

const setVisibility = (v: 'visible' | 'hidden') => {
  Object.defineProperty(document, 'visibilityState', { value: v, configurable: true })
  document.dispatchEvent(new Event('visibilitychange'))
}

afterEach(() => {
  scope?.stop()
  scope = null
  vi.useRealTimers()
  setVisibility('visible')
})

/** Lets the requests under way settle, on the fake clock without moving it. */
async function flush() {
  await vi.advanceTimersByTimeAsync(0)
}

/** The page loaded, signed in and not locked (unless `over` says otherwise), on a fake clock. */
async function load(over: Partial<AuthState> = {}) {
  vi.useFakeTimers()
  answer('GET /api/auth/state', state(true, true, API_VERSION, over))
  scope = effectScope()
  scope.run(() => startLockWatch())
  await loadState()
}

const posts = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path)
const key = () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a' }))
const minutes = (n: number) => n * 60_000

/** Another tab of this address, as the test plays it: what it received, and how to post. */
function otherTab() {
  const channel = new FakeBroadcastChannel(CHANNEL)
  const received: LockMessage[] = []
  channel.onmessage = (e) => received.push(e.data as LockMessage)
  return { received, post: (m: LockMessage) => channel.postMessage(m) }
}

describe('the lock state', () => {
  it('loads the lock state', async () => {
    const device = { ...DEVICE, name: 'Safari on iPhone', passkey: true }
    await load({ lockAfterSecs: 60, device })
    expect(lockState).toMatchObject({ locked: false, lockAfterSecs: 60, device })

    answer('GET /api/auth/state', state(true, true, API_VERSION, { locked: true }))
    await loadState()
    expect(lockState.locked).toBe(true)
    // The core said so: it is not told back.
    expect(posts('/api/lock')).toHaveLength(0)

    answer('GET /api/auth/state', state(true, false))
    await loadState()
    expect(lockState).toMatchObject({ locked: false, device: null })
  })
})

describe('the clock', () => {
  it('locks five minutes after the last action', async () => {
    await load()
    vi.advanceTimersByTime(minutes(1))
    key()
    vi.advanceTimersByTime(minutes(4) + 50_000)
    expect(lockState.locked).toBe(false)
    expect(posts('/api/lock')).toHaveLength(0)
    vi.advanceTimersByTime(10_000)
    expect(lockState.locked).toBe(true)
    expect(posts('/api/lock')).toHaveLength(1)
  })

  it('keeps unlocked while used', async () => {
    await load()
    for (let i = 0; i < 60; i++) {
      vi.advanceTimersByTime(10_000)
      key()
    }
    expect(lockState.locked).toBe(false)
    // Each kind of use counts.
    for (const e of [
      new PointerEvent('pointerdown'),
      new WheelEvent('wheel'),
      new Event('touchstart'),
      new Event('touchmove'),
    ]) {
      vi.advanceTimersByTime(minutes(4))
      window.dispatchEvent(e)
    }
    vi.advanceTimersByTime(minutes(4))
    expect(lockState.locked).toBe(false)
  })

  it('background things are not actions', async () => {
    await load()
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
    startEvents(0, 'R')
    lastSocket().serverOpen()
    vi.advanceTimersByTime(minutes(4))
    // A session event, a read in the background, the page scrolling itself, the mouse moving,
    // focus, a picture's frame posting.
    lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    lastSocket().serverSend({ seq: 1, type: 'session.text', session: 'S1', data: {} })
    await listSessions()
    window.dispatchEvent(new Event('scroll'))
    document.dispatchEvent(new Event('scroll'))
    window.dispatchEvent(new MouseEvent('mousemove'))
    window.dispatchEvent(new MessageEvent('message', { data: { type: 'activity' } }))
    vi.advanceTimersByTime(minutes(1))
    expect(lockState.locked).toBe(true)
  })

  for (const [name, fire] of [
    ['visible', () => setVisibility('visible')],
    ['pageshow', () => window.dispatchEvent(new Event('pageshow'))],
    ['focus', () => window.dispatchEvent(new Event('focus'))],
    ['online', () => window.dispatchEvent(new Event('online'))],
  ] as const) {
    it(`recomputes at once on return (${name})`, async () => {
      await load()
      // Asleep: the clock moves, no timer runs.
      vi.setSystemTime(Date.now() + minutes(6))
      fire()
      expect(lockState.locked).toBe(true)
      expect(posts('/api/lock')).toHaveLength(1)
    })
  }

  it('a use after sleeping past the limit locks instead', async () => {
    await load()
    vi.setSystemTime(Date.now() + minutes(6))
    key()
    expect(lockState.locked).toBe(true)
    expect(posts('/api/activity')).toHaveLength(0)
  })

  it('nothing counts while locked, nor unlocks', async () => {
    await load()
    lockNow()
    key()
    vi.advanceTimersByTime(minutes(10))
    expect(lockState.locked).toBe(true)
    expect(posts('/api/activity')).toHaveLength(0)
  })
})

describe('before the page locks itself (PRD-40)', () => {
  const stops: (() => void)[] = []
  afterEach(() => {
    for (const stop of stops.splice(0)) stop()
  })
  /** What `onBeforeLock` calls: whether the page was locked and the core told by then. */
  function watched() {
    const seen: { locked: boolean; told: number }[] = []
    stops.push(
      onBeforeLock(() => seen.push({ locked: lockState.locked, told: posts('/api/lock').length })),
    )
    return seen
  }

  for (const [name, lock] of [
    ['a phone going to the background', () => setVisibility('hidden')],
    ['Lock now', () => lockNow()],
    ['no use', () => vi.advanceTimersByTime(minutes(5))],
  ] as const) {
    it(`${name}: called first, once`, async () => {
      setTouchPrimary(true)
      await load()
      const seen = watched()
      lock()
      expect(lockState.locked).toBe(true)
      expect(posts('/api/lock')).toHaveLength(1)
      expect(seen).toEqual([{ locked: false, told: 0 }])
    })
  }

  it('not called when the core or another tab locked it', async () => {
    await load()
    const seen = watched()
    answer('GET /api/sessions', { status: 423, body: { error: { code: 'LOCKED', message: 'm' } } })
    await listSessions().catch(() => {})
    expect(lockState.locked).toBe(true)
    await markUnlocked()
    otherTab().post({ type: 'lock' })
    expect(lockState.locked).toBe(true)
    await markUnlocked()
    startEvents(0, 'R')
    lastSocket().serverClose(4423)
    expect(lockState.locked).toBe(true)
    expect(seen).toEqual([])
  })

  it('locks all the same when one of them fails', async () => {
    await load()
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    stops.push(
      onBeforeLock(() => {
        throw new Error('no')
      }),
    )
    const seen = watched()
    lockNow()
    expect(lockState.locked).toBe(true)
    expect(seen).toHaveLength(1)
    error.mockRestore()
  })
})

describe('reporting use', () => {
  it('reports actions throttled', async () => {
    await load()
    expect(posts('/api/activity')).toHaveLength(0)
    key()
    expect(posts('/api/activity')).toHaveLength(1)
    vi.advanceTimersByTime(2000)
    key()
    vi.advanceTimersByTime(3000)
    key()
    expect(posts('/api/activity')).toHaveLength(1)
    vi.advanceTimersByTime(9_999)
    expect(posts('/api/activity')).toHaveLength(1)
    // Fifteen seconds after the first: the last use is sent.
    vi.advanceTimersByTime(1)
    expect(posts('/api/activity')).toHaveLength(2)
    vi.advanceTimersByTime(minutes(1))
    expect(posts('/api/activity')).toHaveLength(2)
    // A use long after the last report goes at once.
    key()
    expect(posts('/api/activity')).toHaveLength(3)
    expect(posts('/api/activity')[0].body).toBeUndefined()
  })

  it('the throttle follows lockAfterSecs', async () => {
    await load({ lockAfterSecs: 6 })
    key()
    expect(posts('/api/activity')).toHaveLength(1)
    vi.advanceTimersByTime(100)
    key()
    vi.advanceTimersByTime(199)
    expect(posts('/api/activity')).toHaveLength(1)
    vi.advanceTimersByTime(1)
    expect(posts('/api/activity')).toHaveLength(2)
    // And the page locks six seconds after the last use (at the next tick of the clock).
    vi.advanceTimersByTime(5_799)
    expect(lockState.locked).toBe(false)
    vi.advanceTimersByTime(1000)
    expect(lockState.locked).toBe(true)
  })

  it('a failed report is not resent', async () => {
    await load()
    answer('POST /api/activity', 'network-error')
    key()
    await flush()
    expect(posts('/api/activity')).toHaveLength(1)
    expect(session.phase).toBe('ready')
    vi.advanceTimersByTime(minutes(1))
    await flush()
    expect(posts('/api/activity')).toHaveLength(1)
    expect(session.phase).toBe('ready')
  })

  it('a report answered 423 locks the page', async () => {
    await load()
    answer('POST /api/activity', {
      status: 423,
      body: { error: { code: 'LOCKED', message: 'The Hub is locked.' } },
    })
    key()
    await flush()
    expect(lockState.locked).toBe(true)
    expect(posts('/api/lock')).toHaveLength(0)
  })
})

describe('tabs', () => {
  it('tabs share actions', async () => {
    await load()
    const b = otherTab()
    // Used here: the other tab hears of it.
    vi.advanceTimersByTime(minutes(1))
    key()
    expect(b.received).toEqual([{ type: 'activity', at: Date.now() }])

    // Used in the other tab: counted here, not reported from here.
    vi.advanceTimersByTime(minutes(3))
    const reports = posts('/api/activity').length
    b.post({ type: 'activity', at: Date.now() })
    expect(posts('/api/activity')).toHaveLength(reports)
    vi.advanceTimersByTime(minutes(4))
    expect(lockState.locked).toBe(false)
    vi.advanceTimersByTime(minutes(1))
    expect(lockState.locked).toBe(true)
    expect(posts('/api/activity')).toHaveLength(reports)
  })

  it('tabs lock together', async () => {
    await load()
    const b = otherTab()
    lockNow()
    expect(b.received).toContainEqual({ type: 'lock' })

    // Locked in the other tab: locked here, without telling the core again.
    answer('GET /api/auth/state', state(true, true))
    await markUnlocked()
    const locks = posts('/api/lock').length
    b.post({ type: 'lock' })
    expect(lockState.locked).toBe(true)
    expect(posts('/api/lock')).toHaveLength(locks)
  })

  it('tabs unlock together', async () => {
    await load()
    const b = otherTab()
    b.post({ type: 'lock' })
    expect(lockState.locked).toBe(true)
    const reads = calls.filter((c) => c.path === '/api/auth/state').length
    answer('GET /api/auth/state', state(true, true))
    b.post({ type: 'unlock' })
    await flush()
    expect(lockState.locked).toBe(false)
    expect(lockState.returnedFromLock).toBe(true)
    expect(calls.filter((c) => c.path === '/api/auth/state')).toHaveLength(reads + 1)
    // Not told on.
    expect(b.received).not.toContainEqual({ type: 'unlock' })

    // Unlocked here: the other tab is told.
    lockNow()
    await markUnlocked()
    expect(b.received).toContainEqual({ type: 'unlock' })
    expect(lockState.locked).toBe(false)
  })
})

describe('leaving the page', () => {
  it('a computer does not lock when hidden', async () => {
    await load()
    setVisibility('hidden')
    expect(lockState.locked).toBe(false)
    expect(posts('/api/lock')).toHaveLength(0)
    vi.advanceTimersByTime(minutes(4))
    setVisibility('visible')
    expect(lockState.locked).toBe(false)
  })

  it('a touch device locks when hidden', async () => {
    await load()
    setTouchPrimary(true)
    setVisibility('hidden')
    expect(lockState.locked).toBe(true)
    expect(posts('/api/lock')).toHaveLength(1)
    let init = vi.mocked(fetch).mock.calls.at(-1)![1]!
    expect(init.keepalive).toBe(true)

    // Back: told again, still locked.
    setVisibility('visible')
    expect(posts('/api/lock')).toHaveLength(2)
    init = vi.mocked(fetch).mock.calls.at(-1)![1]!
    expect(init.keepalive).toBeFalsy()
    expect(lockState.locked).toBe(true)
    // Only once.
    setVisibility('visible')
    expect(posts('/api/lock')).toHaveLength(2)
  })

  it('system dialogs do not count as leaving', async () => {
    await load()
    setTouchPrimary(true)
    let close!: () => void
    const dialog = withSystemDialog(() => new Promise<void>((r) => (close = r)))
    setVisibility('hidden')
    setVisibility('visible')
    expect(lockState.locked).toBe(false)
    close()
    await dialog
    vi.advanceTimersByTime(1000)
    setVisibility('hidden')
    setVisibility('visible')
    expect(lockState.locked).toBe(false)
    vi.advanceTimersByTime(1)
    setVisibility('hidden')
    expect(lockState.locked).toBe(true)
    expect(posts('/api/lock')).toHaveLength(1)
  })

  it('lock now', async () => {
    await load()
    const b = otherTab()
    lockNow()
    expect(lockState.locked).toBe(true)
    expect(posts('/api/lock')).toHaveLength(1)
    const init = vi.mocked(fetch).mock.calls.at(-1)![1]!
    expect(init.keepalive).toBe(true)
    expect(b.received).toEqual([{ type: 'lock' }])
    // Already locked: nothing more.
    lockNow()
    expect(posts('/api/lock')).toHaveLength(1)
  })
})
