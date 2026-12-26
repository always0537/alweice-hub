// The lock screen's Unlock with fingerprint (PRD-27, I8): App fills LockScreen's `passkey` slot.
// The browser's passkeys are tests/credentials.ts' stand-in.
import { describe, expect, it } from 'vitest'
import { API_VERSION, type DeviceInfo } from '../src/api'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { texts } from '../src/texts'
import {
  ASSERTED_JSON,
  cancelled,
  credentials,
  getAnswers,
  UNLOCK_OPTIONS,
  useFakeCredentials,
} from './credentials'
import { answer, calls, DEVICE, error, open, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()
useFakeCredentials()

const WITH_PASSKEY = { ...DEVICE, passkey: true }
const OPTIONS = { status: 200, body: { publicKey: UNLOCK_OPTIONS } }

/** The page opened on a locked device described by `device`; unlocked on the next read. */
async function openLocked(device: Partial<DeviceInfo> = {}) {
  const on = { ...WITH_PASSKEY, ...device }
  answer(
    'GET /api/auth/state',
    state(true, true, API_VERSION, { locked: true, device: on }),
    state(true, true, API_VERSION, { device: on }),
  )
  await open('/')
  expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)
}

const unlockButton = () => wrapper.get('[data-test=lock-passkey]')
const shown = () => wrapper.get('[data-test=lock-error]').text()
const sent = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path)

async function press() {
  await unlockButton().trigger('click')
  await settle()
}

describe('unlocking with the fingerprint', () => {
  it('shows unlock', async () => {
    await openLocked()
    expect(unlockButton().text()).toBe('Unlock')
    expect(unlockButton().classes()).toContain('bg-accent')
    expect(wrapper.find('[data-test=lock-use-password]').exists()).toBe(true)
    expect(wrapper.find('[data-test=lock-password]').exists()).toBe(false)
    // Nothing asked before it is pressed.
    expect(credentials.get).not.toHaveBeenCalled()
  })

  it('is not there without a passkey, or where one cannot be used', async () => {
    for (const device of [{ passkey: false }, { passkeyAvailable: 'use_localhost' as const }]) {
      await openLocked(device)
      expect(wrapper.find('[data-test=lock-passkey]').exists()).toBe(false)
      expect(wrapper.find('[data-test=lock-password]').exists()).toBe(true)
      wrapper.unmount()
    }
  })

  it('unlocks with the passkey', async () => {
    answer('POST /api/unlock/passkey/options', OPTIONS)
    answer('POST /api/unlock/passkey', { status: 204 })
    await openLocked()
    const before = calls.length
    await press()
    const order = calls
      .slice(before)
      .map((c) => `${c.method} ${c.path}`)
      .filter((c) => c !== 'POST /api/activity')
    expect(order.slice(0, 3)).toEqual([
      'POST /api/unlock/passkey/options',
      'POST /api/unlock/passkey',
      'GET /api/auth/state',
    ])
    expect(credentials.get).toHaveBeenCalledTimes(1)
    expect(JSON.parse(sent('/api/unlock/passkey')[0]!.body!)).toEqual({ credential: ASSERTED_JSON })
    expect(lockState.locked).toBe(false)
    expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(false)
    expect(wrapper.find('[data-test=sidebar]').exists()).toBe(true)
  })

  it('a cancelled check shows the message', async () => {
    answer('POST /api/unlock/passkey/options', OPTIONS)
    answer('POST /api/unlock/passkey', { status: 204 })
    getAnswers({ reject: cancelled() })
    await openLocked()
    await press()
    expect(shown()).toBe("Couldn't verify it's you. Try again or use your password.")
    expect(shown()).toBe(texts.passkeyCheckFailed)
    expect(sent('/api/unlock/passkey')).toHaveLength(0)
    expect(lockState.locked).toBe(true)
    // It can be pressed again, or the password used instead.
    expect(unlockButton().attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-test=lock-use-password]').exists()).toBe(true)
  })

  it("shows the core's message on the lock screen", async () => {
    const noPasskey = error(409, 'NO_PASSKEY', "Fingerprint unlock isn't set up on this device.")
    answer('POST /api/unlock/passkey/options', noPasskey, OPTIONS)
    await openLocked()
    await press()
    expect(shown()).toBe(noPasskey.body.error.message)
    expect(credentials.get).not.toHaveBeenCalled()

    for (const failure of [
      error(400, 'PASSKEY_INVALID', "Couldn't verify it's you. Try again or use your password."),
      error(400, 'PASSKEY_EXPIRED', 'That took too long. Try again.'),
    ]) {
      answer('POST /api/unlock/passkey', failure)
      await press()
      expect(shown()).toBe(failure.body.error.message)
      expect(lockState.locked).toBe(true)
    }
    // Not counted as a wrong password, and still signed in.
    expect(session.signedIn).toBe(true)
  })

  it('unreachable while unlocking', async () => {
    answer('POST /api/unlock/passkey/options', 'network-error')
    await openLocked()
    await press()
    // Nothing said here; the app's own "Can't reach" page is not shown either.
    expect(shown()).toBe('')
    expect(session.phase).toBe('ready')
    expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)
    expect(unlockButton().attributes('disabled')).toBeUndefined()

    // The answer lost on the way: the same.
    answer('POST /api/unlock/passkey/options', OPTIONS)
    answer('POST /api/unlock/passkey', { status: 503 })
    await press()
    expect(sent('/api/unlock/passkey')).toHaveLength(1)
    expect(shown()).toBe('')
    expect(session.phase).toBe('ready')
    expect(unlockButton().attributes('disabled')).toBeUndefined()
  })
})
