// The lock screen (PRD-27): the whole page while locked, nothing of the workspace kept, unlocking
// with the password, the quiet reads while locked, and Sign out.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { effectScope, h, type EffectScope } from 'vue'
import { createMemoryHistory } from 'vue-router'
import { API_VERSION, type Item, type Session } from '../src/api'
import LockScreen from '../src/components/LockScreen.vue'
import { lockNow, lockState, startLockWatch } from '../src/lock'
import { makeRouter } from '../src/router'
import { resetSession, session } from '../src/session'
import { sessionsState } from '../src/sessions'
import { texts } from '../src/texts'
import {
  answer,
  calls,
  DEVICE,
  error,
  lastSocket,
  open,
  router,
  sessionOf,
  setTouchPrimary,
  settle,
  signOut,
  sockets,
  state,
  useFakeCore,
  wrapper,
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

const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }

/** What `GET /api/sessions/S1/items` answers: these items. */
function items(id: string, list: Item[]) {
  answer(`GET /api/sessions/${id}/items`, {
    status: 200,
    body: {
      items: list,
      unavailable: false,
      session: sessionOf(id, { state: 'running', title: 'Quarterly secrets' }),
      pending: [],
      queued: [],
      turnRunning: false,
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
    },
  })
}

const S1 = sessionOf('S1', { state: 'running', title: 'Quarterly secrets' })

/** Signed in with S1 on the list and `path` open, the events connected. */
async function openWith(path: string, sessions: Session[] = [S1]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  items('S1', [
    { type: 'user', text: 'the launch code is 1234' },
    { type: 'assistant', text: 'noted the launch code' },
  ])
  await open(path)
  lastSocket().serverOpen()
  lastSocket().serverSend(hello)
  await settle()
}

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const lockScreen = () => byTest('lock-screen')
const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/auth/state').length
const posts = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path)

async function typePassword(password: string) {
  await byTest('lock-password').setValue(password)
  await wrapper.get('[data-test=lock-screen] form').trigger('submit')
}

describe('locking', () => {
  it('locking clears the page', async () => {
    await openWith('/sessions/S1')
    expect(wrapper.html()).toContain('Quarterly secrets')
    expect(wrapper.html()).toContain('the launch code is 1234')
    const socket = lastSocket()
    vi.useFakeTimers()

    lockNow()
    await vi.advanceTimersByTimeAsync(0)
    expect(lockScreen().exists()).toBe(true)
    const html = wrapper.html()
    expect(html).not.toContain('Quarterly secrets')
    expect(html).not.toContain('launch code')
    expect(byTest('sidebar').exists()).toBe(false)
    expect(byTest('content').exists()).toBe(false)
    expect(document.title).toBe(texts.appName)
    expect(sessionsState.sessions).toBe(null)
    expect(sessionsState.agents).toBe(null)
    // The events stopped, for good while locked.
    expect(socket.closedWith).not.toBe(null)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(sockets).toHaveLength(1)
    // The address stays.
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
  })

  it('a page loaded locked shows the lock screen at once', async () => {
    answer('GET /api/auth/state', state(true, true, API_VERSION, { locked: true }))
    await open('/sessions/S1')
    expect(lockScreen().exists()).toBe(true)
    expect(calls.filter((c) => c.path === '/api/sessions')).toHaveLength(0)
    expect(sockets).toHaveLength(0)
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
  })

  it('a touch device shows the lock screen when back', async () => {
    await openWith('/')
    scope = effectScope()
    scope.run(() => startLockWatch())
    setTouchPrimary(true)
    setVisibility('hidden')
    await settle()
    expect(lockScreen().exists()).toBe(true)
    setVisibility('visible')
    await settle()
    expect(lockScreen().exists()).toBe(true)
    expect(posts('/api/lock')).toHaveLength(2)
  })
})

describe('the lock screen', () => {
  it('shows the password form', async () => {
    await openWith('/')
    lockNow()
    await settle()
    expect(lockScreen().find('h1').text()).toBe('Alweice Hub is locked')
    expect(byTest('lock-device-name').text()).toBe('Chrome on Windows')
    const input = byTest('lock-password')
    expect(input.attributes('type')).toBe('password')
    expect(input.attributes('autocomplete')).toBe('off')
    expect(wrapper.get('label[for=lock-password]').text()).toBe('Password')
    expect(byTest('lock-unlock').text()).toBe('Unlock')
    expect(byTest('lock-sign-out').text()).toBe('Sign out')
    expect(byTest('lock-use-password').exists()).toBe(false)
    expect(byTest('lock-unreachable').exists()).toBe(false)
  })

  describe('with a passkey', () => {
    let unlockedBy: (() => Promise<void>) | null = null

    /** The lock screen alone, with a stand-in for the passkey button in its slot. */
    async function mountAlone(device = { ...DEVICE, passkey: true }) {
      session.phase = 'ready'
      session.signedIn = true
      lockState.locked = true
      lockState.device = device
      const r = makeRouter(createMemoryHistory())
      await r.push('/sessions/S1')
      return mount(LockScreen, {
        global: { plugins: [r] },
        attachTo: document.body,
        slots: {
          passkey: (props: {
            unlocked: () => Promise<void>
            fail: (message: string) => void
            usePassword: () => void
          }) => {
            unlockedBy = props.unlocked
            return [
              h('button', { 'data-test': 'fake-fail', onClick: () => props.fail('X') }, 'Fail'),
              h('button', { 'data-test': 'fake-switch', onClick: props.usePassword }, 'Switch'),
            ]
          },
        },
      })
    }

    it('shows the passkey slot first', async () => {
      const w = await mountAlone()
      expect(w.find('[data-test=fake-fail]').exists()).toBe(true)
      expect(w.find('[data-test=lock-password]').exists()).toBe(false)
      const link = w.get('[data-test=lock-use-password]')
      expect(link.text()).toBe('Use password instead')
      await link.trigger('click')
      expect(w.find('[data-test=lock-password]').exists()).toBe(true)
      expect(w.find('[data-test=fake-fail]').exists()).toBe(false)
      w.unmount()

      // A passkey this address cannot use: the password only.
      for (const passkeyAvailable of ['needs_https', 'use_localhost', 'needs_hostname'] as const) {
        const other = await mountAlone({ ...DEVICE, passkey: true, passkeyAvailable })
        expect(other.find('[data-test=fake-fail]').exists()).toBe(false)
        expect(other.find('[data-test=lock-use-password]').exists()).toBe(false)
        expect(other.find('[data-test=lock-password]').exists()).toBe(true)
        other.unmount()
      }
    })

    it('slot props', async () => {
      const w = await mountAlone()
      await w.get('[data-test=fake-fail]').trigger('click')
      expect(w.get('[data-test=lock-error]').text()).toBe('X')
      await w.get('[data-test=fake-switch]').trigger('click')
      expect(w.find('[data-test=lock-password]').exists()).toBe(true)
      w.unmount()

      const again = await mountAlone()
      answer('GET /api/auth/state', state(true, true))
      await unlockedBy!()
      expect(lockState.locked).toBe(false)
      expect(calls.at(-1)).toMatchObject({ method: 'GET', path: '/api/auth/state' })
      again.unmount()
    })
  })

  it('unlocks with the password', async () => {
    await openWith('/sessions/S1')
    lockNow()
    await settle()
    const listReads = calls.filter((c) => c.path === '/api/sessions').length
    answer('POST /api/unlock', { status: 204 })
    const before = reads()
    await typePassword('hunter22')
    await settle()
    expect(posts('/api/unlock')).toHaveLength(1)
    expect(JSON.parse(posts('/api/unlock')[0].body!)).toEqual({ password: 'hunter22' })
    expect(reads()).toBe(before + 1)
    expect(lockScreen().exists()).toBe(false)
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    // Loaded again, as after signing in.
    expect(calls.filter((c) => c.path === '/api/sessions')).toHaveLength(listReads + 1)
    expect(sockets).toHaveLength(2)
    expect(byTest('sidebar').exists()).toBe(true)
    expect(wrapper.html()).toContain('the launch code is 1234')
  })

  it('shows attempts left', async () => {
    await openWith('/')
    lockNow()
    await settle()
    answer('POST /api/unlock', error(401, 'WRONG_PASSWORD', 'Wrong password. 3 attempts left.'))
    await typePassword('nope')
    await settle()
    expect(byTest('lock-error').text()).toBe('Wrong password. 3 attempts left.')
    expect(lockScreen().exists()).toBe(true)
    expect((byTest('lock-password').element as HTMLInputElement).value).toBe('')
    expect(session.signedIn).toBe(true)
  })

  it('the fifth miss signs out', async () => {
    await openWith('/sessions/S1')
    lockNow()
    await settle()
    answer(
      'POST /api/unlock',
      error(401, 'UNLOCK_SIGNED_OUT', "Too many wrong passwords. You've been signed out."),
    )
    await typePassword('nope')
    await settle()
    expect(lockScreen().exists()).toBe(false)
    expect(router.currentRoute.value.path).toBe('/login')
    expect(byTest('signed-out').text()).toBe("Too many wrong passwords. You've been signed out.")
  })

  it('the Unlock button waits for the answer', async () => {
    await openWith('/')
    lockNow()
    await settle()
    answer('POST /api/unlock', 'pending')
    await typePassword('pw')
    expect(byTest('lock-unlock').attributes('disabled')).toBeDefined()
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    expect(posts('/api/unlock')).toHaveLength(1)
  })

  it('signs out from the lock screen', async () => {
    await openWith('/sessions/S1')
    lockNow()
    await settle()
    answer('POST /api/auth/logout', { status: 204 })
    await byTest('lock-sign-out').trigger('click')
    await settle()
    expect(posts('/api/auth/logout')).toHaveLength(1)
    expect(router.currentRoute.value.path).toBe('/login')
    expect(lockScreen().exists()).toBe(false)
    expect(byTest('signed-out').exists()).toBe(false)
    expect(wrapper.find('form').exists()).toBe(true)
  })
})

describe('reading the state while locked', () => {
  /** Locked on the fake clock (the lock screen's timers are fake). */
  async function locked(path = '/sessions/S1') {
    await openWith(path)
    vi.useFakeTimers()
    lockNow()
    await vi.advanceTimersByTimeAsync(0)
  }
  const unreachableLine = () => byTest('lock-unreachable')

  it('stays put when the Hub is unreachable', async () => {
    await locked()
    answer('POST /api/unlock', 'network-error')
    answer('GET /api/auth/state', 'network-error')
    await typePassword('pw')
    await vi.advanceTimersByTimeAsync(0)
    expect(unreachableLine().text()).toBe("Can't reach the Hub. Retrying…")
    expect(lockScreen().exists()).toBe(true)
    expect(byTest('unreachable').exists()).toBe(false)
    expect(session.phase).toBe('ready')

    // Read again every 5 seconds.
    const before = reads()
    await vi.advanceTimersByTimeAsync(4_999)
    expect(reads()).toBe(before)
    await vi.advanceTimersByTimeAsync(1)
    expect(reads()).toBe(before + 1)
    expect(unreachableLine().exists()).toBe(true)

    // Answered: the line goes, and the reads go back to every 20 seconds.
    answer('GET /api/auth/state', state(true, true, API_VERSION, { locked: true }))
    await vi.advanceTimersByTimeAsync(5_000)
    expect(reads()).toBe(before + 2)
    expect(unreachableLine().exists()).toBe(false)
    expect(lockScreen().exists()).toBe(true)
    await vi.advanceTimersByTimeAsync(19_999)
    expect(reads()).toBe(before + 2)
    await vi.advanceTimersByTimeAsync(1)
    expect(reads()).toBe(before + 3)
  })

  it('polling shows unreachable', async () => {
    await locked()
    const before = reads()
    answer('GET /api/auth/state', 'network-error')
    await vi.advanceTimersByTimeAsync(20_000)
    expect(reads()).toBe(before + 1)
    expect(unreachableLine().text()).toBe("Can't reach the Hub. Retrying…")
    expect(byTest('unreachable').exists()).toBe(false)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(reads()).toBe(before + 2)
    answer('GET /api/auth/state', state(true, true, API_VERSION, { locked: true }))
    await vi.advanceTimersByTimeAsync(5_000)
    expect(reads()).toBe(before + 3)
    expect(unreachableLine().exists()).toBe(false)
  })

  it('polls the state while locked: signed out', async () => {
    await locked()
    answer('GET /api/auth/state', state(true, true, API_VERSION, { locked: true }))
    const before = reads()
    await vi.advanceTimersByTimeAsync(20_000)
    expect(reads()).toBe(before + 1)
    expect(lockScreen().exists()).toBe(true)
    answer('GET /api/auth/state', state(true, false))
    await vi.advanceTimersByTimeAsync(20_000)
    vi.useRealTimers()
    await settle()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(byTest('signed-out').text()).toBe('Signed out. Please sign in again.')
  })

  it('a lock the core never got is sent again, not undone', async () => {
    await openWith('/sessions/S1')
    vi.useFakeTimers()
    answer('POST /api/lock', 'network-error')
    lockNow()
    await vi.advanceTimersByTimeAsync(0)
    expect(posts('/api/lock')).toHaveLength(1)
    // The core, not told, says not locked: still locked here, and told again.
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/lock', { status: 204 })
    await vi.advanceTimersByTimeAsync(20_000)
    expect(lockScreen().exists()).toBe(true)
    expect(posts('/api/lock')).toHaveLength(2)
    // Taken now: "not locked" from here on means unlocked elsewhere.
    await vi.advanceTimersByTimeAsync(20_000)
    vi.useRealTimers()
    await settle()
    expect(lockScreen().exists()).toBe(false)
  })

  it('polls the state while locked: unlocked elsewhere', async () => {
    await locked()
    const listReads = calls.filter((c) => c.path === '/api/sessions').length
    answer('GET /api/auth/state', state(true, true))
    await vi.advanceTimersByTimeAsync(20_000)
    vi.useRealTimers()
    await settle()
    expect(lockScreen().exists()).toBe(false)
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(calls.filter((c) => c.path === '/api/sessions')).toHaveLength(listReads + 1)
    expect(byTest('sidebar').exists()).toBe(true)
  })
})

describe('the draft', () => {
  // Every conversation's draft, as kept in localStorage (PRD-37 decision 39).
  const drafts = () =>
    JSON.parse(localStorage.getItem('alweice-draft-v2') ?? 'null') as Record<string, string> | null
  const input = () => byTest('chat-input').element as HTMLTextAreaElement

  async function unlockWithPassword() {
    answer('POST /api/unlock', { status: 204 })
    answer('GET /api/auth/state', state(true, true))
    await typePassword('pw')
    await settle()
  }

  it('keeps the draft', async () => {
    await openWith('/sessions/S1')
    await byTest('chat-input').setValue('hello')
    lockNow()
    await settle()
    expect(drafts()).toEqual({ 'local/S1': 'hello' })
    // Not on the page while locked.
    expect(wrapper.html()).not.toContain('hello')

    await unlockWithPassword()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(input().value).toBe('hello')
    expect(document.activeElement).toBe(input())
    // Put back, and still kept.
    expect(drafts()).toEqual({ 'local/S1': 'hello' })
  })

  it('nothing typed: nothing kept', async () => {
    await openWith('/sessions/S1')
    await byTest('chat-input').setValue('   ')
    lockNow()
    await settle()
    expect(drafts()?.['local/S1']).toBeUndefined()
  })

  it('the draft survives a reload', async () => {
    await openWith('/sessions/S1')
    await byTest('chat-input').setValue('hello')
    lockNow()
    await settle()
    // Loaded again while locked: the core says so.
    wrapper.unmount()
    answer('GET /api/auth/state', state(true, true, API_VERSION, { locked: true }))
    await open('/sessions/S1')
    expect(lockScreen().exists()).toBe(true)
    expect(drafts()).toEqual({ 'local/S1': 'hello' })

    await unlockWithPassword()
    expect(input().value).toBe('hello')
    expect(document.activeElement).toBe(input())
    expect(drafts()).toEqual({ 'local/S1': 'hello' })
  })

  it('another conversation does not take it', async () => {
    localStorage.setItem('alweice-draft-v2', JSON.stringify({ 'local/S9': 'later' }))
    await openWith('/sessions/S1')
    expect(input().value).toBe('')
    expect(drafts()).toEqual({ 'local/S9': 'later' })
  })

  it('the draft goes on send and sign-out', async () => {
    const keep = () =>
      localStorage.setItem('alweice-draft-v2', JSON.stringify({ 'local/S9': 'later' }))
    // Sent: that conversation's draft only.
    keep()
    await openWith('/sessions/S1')
    answer('POST /api/sessions/S1/prompts', { status: 202, body: { queueId: 'q1' } })
    await byTest('chat-input').setValue('go')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await settle()
    expect(posts('/api/sessions/S1/prompts')).toHaveLength(1)
    expect(drafts()).toEqual({ 'local/S9': 'later' })

    // Signed out: all of them, and the text left in the field is not written back.
    await byTest('chat-input').setValue('unsent')
    answer('POST /api/auth/logout', { status: 204 })
    await signOut()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(localStorage.getItem('alweice-draft-v2')).toBe(null)
    wrapper.unmount()

    // Removed: a 401 (on a page loaded again), with text in the field.
    resetSession()
    keep()
    await openWith('/sessions/S1')
    expect(drafts()).not.toBe(null)
    answer('POST /api/sessions/S1/prompts', error(401, 'UNAUTHORIZED', 'Sign in first.'))
    await byTest('chat-input').setValue('go')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
    await settle()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(localStorage.getItem('alweice-draft-v2')).toBe(null)
  })
})
