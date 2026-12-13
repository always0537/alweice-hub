import { afterEach, describe, expect, it, vi } from 'vitest'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { registerTabSeq, startSessions } from '../src/sessions'
import {
  answer,
  calls,
  lastSocket,
  open,
  router,
  sessionOf,
  settle,
  sockets,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

afterEach(() => {
  vi.useRealTimers()
})

const url = (since: number, run: string) =>
  `ws://${location.host}/api/events?since=${since}&run=${run}`

const hello = (run: string) => ({
  machine: 'local',
  seq: 0,
  type: 'hello',
  session: null,
  data: { run },
})
const event = (seq: number, type = 'session.turn_started', id = 'S1', data: unknown = {}) => ({
  machine: 'local',
  seq,
  type,
  session: id,
  data,
})

describe('events', () => {
  it('connects after the list and reconnects with the last seq', async () => {
    vi.useFakeTimers()
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 9, run: 'R0' } })
    // The quota snapshot as new as the list, so the list's seq is the since.
    answer('GET /api/quotas', { status: 200, body: { seq: 9, quotas: [] } })
    // Not before the list is known.
    const loading = startSessions()
    expect(sockets).toHaveLength(0)
    await loading
    expect(sockets.map((s) => s.url)).toEqual([url(9, 'R0')])

    // Messages move the seq; a drop reconnects a second later from the last one, of hello's run.
    lastSocket().serverOpen()
    lastSocket().serverSend(hello('R1'))
    lastSocket().serverSend(event(12))
    lastSocket().serverSend(event(13, 'session.text', 'S2', { messageId: 'm', delta: 'x' }))
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(999)
    expect(sockets).toHaveLength(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(sockets.map((s) => s.url)).toEqual([url(9, 'R0'), url(13, 'R1')])

    // Loading the list again (e.g. after removing an agent) keeps the connection.
    await startSessions()
    expect(sockets).toHaveLength(2)
  })

  it('a tab read before the first connection moves its since back, only that once', async () => {
    vi.useFakeTimers()
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 9, run: 'R0' } })
    // The quota snapshot as new as the list, so the list's seq is the since.
    answer('GET /api/quotas', { status: 200, body: { seq: 9, quotas: [] } })
    registerTabSeq('S1', 5)
    registerTabSeq('S2', 7)
    await startSessions()
    expect(lastSocket().url).toBe(url(5, 'R0'))

    // After that the last seq received counts, whatever is registered.
    lastSocket().serverOpen()
    lastSocket().serverSend(hello('R0'))
    registerTabSeq('S3', 1)
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(1000)
    expect(lastSocket().url).toBe(url(5, 'R0'))
    lastSocket().serverSend(event(20))
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(1000)
    expect(lastSocket().url).toBe(url(20, 'R0'))
  })

  it('reconnecting and signed out', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 3, run: 'R' },
    })
    await open('/agents')
    vi.useFakeTimers()
    const banner = () => wrapper.find('[data-test=reconnecting]')
    const tick = async (ms: number) => {
      await vi.advanceTimersByTimeAsync(ms)
    }
    expect(sockets).toHaveLength(1)

    // The first connection has not worked yet: nothing "dropped", so no banner.
    lastSocket().serverClose(1006)
    await tick(0)
    expect(banner().exists()).toBe(false)
    await tick(1000)
    expect(sockets).toHaveLength(2)
    lastSocket().serverOpen()
    lastSocket().serverSend(hello('R'))
    await tick(0)
    expect(banner().exists()).toBe(false)

    // Connected once, then dropped: shown, and tried again every second, for as long as it takes.
    lastSocket().serverClose(1006)
    await tick(0)
    expect(banner().text()).toBe('Lost the connection to Alweice Hub. Reconnecting…')
    for (let i = 3; i <= 5; i++) {
      await tick(1000)
      expect(sockets).toHaveLength(i)
      lastSocket().serverClose(1006)
      await tick(0)
      expect(banner().text()).toBe('Lost the connection to Alweice Hub. Reconnecting…')
    }
    // Back: gone once hello arrives.
    await tick(1000)
    lastSocket().serverOpen()
    await tick(0)
    expect(banner().exists()).toBe(true)
    lastSocket().serverSend(hello('R'))
    await tick(0)
    expect(banner().exists()).toBe(false)

    // 4401: signed out, to /login with the notice, and no more connections.
    const count = sockets.length
    lastSocket().serverClose(4401)
    await tick(0)
    vi.useRealTimers()
    await settle()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('[data-test=signed-out]').text()).toBe('Signed out. Please sign in again.')
    expect(banner().exists()).toBe(false)
    await new Promise((r) => setTimeout(r, 1100))
    expect(sockets).toHaveLength(count)
  })

  it('signing out closes the connection', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
    const socket = lastSocket()
    session.signedIn = false
    await settle()
    expect(socket.closedWith).not.toBeNull()
    socket.serverClose(1000)
    await new Promise((r) => setTimeout(r, 1100))
    expect(sockets).toHaveLength(1)
  })
})

describe('a locked device (PRD-27)', () => {
  /** Signed in on /agents, the first connection opened (not greeted yet). */
  async function signedIn() {
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
    vi.useFakeTimers()
    expect(sockets).toHaveLength(1)
  }
  const stateReads = () => calls.filter((c) => c.path === '/api/auth/state').length

  it('4423 locks and does not reconnect', async () => {
    await signedIn()
    lastSocket().serverOpen()
    lastSocket().serverSend(hello('R'))
    const reads = stateReads()
    lastSocket().serverClose(4423)
    await vi.advanceTimersByTimeAsync(5000)
    expect(lockState.locked).toBe(true)
    expect(sockets).toHaveLength(1)
    // The core said so: neither told back nor asked.
    expect(calls.filter((c) => c.path === '/api/lock')).toHaveLength(0)
    expect(stateReads()).toBe(reads)
    vi.useRealTimers()
    await settle()
    expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)
  })

  it('closed before hello: locked', async () => {
    await signedIn()
    const reads = stateReads()
    answer('GET /api/auth/state', state(true, true, 1, { locked: true }))
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(0)
    expect(stateReads()).toBe(reads + 1)
    expect(lockState.locked).toBe(true)
    await vi.advanceTimersByTimeAsync(5000)
    expect(sockets).toHaveLength(1)
  })

  it('closed before hello: signed out', async () => {
    await signedIn()
    answer('GET /api/auth/state', state(true, false))
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(5000)
    expect(sockets).toHaveLength(1)
    vi.useRealTimers()
    await settle()
    expect(session.signedIn).toBe(false)
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('[data-test=signed-out]').text()).toBe('Signed out. Please sign in again.')
  })

  it('closed before hello: reconnects', async () => {
    await signedIn()
    // Neither signed out nor locked: again a second later, as before.
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(999)
    expect(sockets).toHaveLength(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(sockets).toHaveLength(2)
    // The state cannot be read: also again.
    answer('GET /api/auth/state', 'network-error')
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(1000)
    expect(sockets).toHaveLength(3)
    expect(session.phase).toBe('ready')
    expect(lockState.locked).toBe(false)
    // Greeted, then dropped: no read, straight on.
    const reads = stateReads()
    lastSocket().serverOpen()
    lastSocket().serverSend(hello('R'))
    lastSocket().serverClose(1006)
    await vi.advanceTimersByTimeAsync(1000)
    expect(sockets).toHaveLength(4)
    expect(stateReads()).toBe(reads)
  })
})
