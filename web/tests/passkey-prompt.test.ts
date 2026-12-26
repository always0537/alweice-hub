// The question right after signing in (PRD-27 decision 9): set up fingerprint unlock now? The
// browser's passkeys are tests/credentials.ts' stand-in.
import { describe, expect, it } from 'vitest'
import { API_VERSION, type DeviceInfo } from '../src/api'
import { lockState } from '../src/lock'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import {
  createAnswers,
  CREATED,
  CREATED_JSON,
  cancelled,
  credentials,
  REGISTER_OPTIONS,
  useFakeCredentials,
} from './credentials'
import { answer, calls, DEVICE, error, open, settle, signIn, state, useFakeCore, wrapper } from './harness'

useFakeCore()
useFakeCredentials()

const signedIn = (device: Partial<DeviceInfo> = {}) =>
  state(true, true, API_VERSION, { device: { ...DEVICE, ...device } })
const OPTIONS = { status: 200, body: { publicKey: REGISTER_OPTIONS } }

/** Signs in through /login on a device described by `device`. */
async function signInOn(device: Partial<DeviceInfo> = {}) {
  answer('GET /api/auth/state', state(true, false), signedIn(device), signedIn({ ...device, passkey: true }))
  answer('POST /api/auth/login', { status: 204 })
  await open('/login')
  await signIn('pw')
}

const dialog = () => wrapper.find('[role=dialog]')
const title = () => document.getElementById(dialog().attributes('aria-labelledby')!)?.textContent
const setUpButton = () => wrapper.get('[data-test=passkey-set-up]')
const shown = () => wrapper.get('[data-test=passkey-prompt-error]').text()
const sent = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path)
const bodyOf = (path: string) => JSON.parse(sent(path).at(-1)!.body!)

describe('the question after signing in', () => {
  it('asks once after signing in', async () => {
    await signInOn()
    expect(ui.dialog).toBe('passkeyPrompt')
    expect(title()).toBe('Unlock with fingerprint or face next time?')
    expect(setUpButton().text()).toBe('Set up')
    expect(wrapper.get('[data-test=passkey-not-now]').text()).toBe('Not now')
    // Nothing asked of the core or the browser yet.
    expect(sent('/api/passkey/register/options')).toHaveLength(0)
    expect(credentials.create).not.toHaveBeenCalled()
  })

  it('does not ask where fingerprint unlock cannot be used, or is already set up', async () => {
    for (const passkeyAvailable of ['needs_https', 'use_localhost', 'needs_hostname'] as const) {
      await signInOn({ passkeyAvailable })
      expect(wrapper.find('[data-test=sidebar]').exists()).toBe(true)
      expect(ui.dialog).toBe('none')
      expect(dialog().exists()).toBe(false)
      wrapper.unmount()
      resetSession()
      resetSessions()
    }
    await signInOn({ passkey: true })
    expect(ui.dialog).toBe('none')
  })

  it('not now does not ask again', async () => {
    await signInOn()
    await wrapper.get('[data-test=passkey-not-now]').trigger('click')
    await settle()
    expect(dialog().exists()).toBe(false)
    expect(sent('/api/passkey/register/options')).toHaveLength(0)

    // Loading the page again, still signed in without a passkey: not asked.
    wrapper.unmount()
    resetSession()
    resetSessions()
    answer('GET /api/auth/state', signedIn())
    await open('/')
    expect(wrapper.find('[data-test=sidebar]').exists()).toBe(true)
    expect(ui.dialog).toBe('none')
  })

  it('sets up within a minute', async () => {
    answer('POST /api/passkey/register/options', OPTIONS)
    answer('POST /api/passkey/register', { status: 204 })
    await signInOn()
    expect(lockState.device?.passkey).toBe(false)
    await setUpButton().trigger('click')
    await settle()
    expect(bodyOf('/api/passkey/register/options')).toEqual({})
    expect(credentials.create).toHaveBeenCalledTimes(1)
    expect(bodyOf('/api/passkey/register')).toEqual({ credential: CREATED_JSON })
    expect(dialog().exists()).toBe(false)
    // The auth state read again after saving it: the device has a passkey now.
    const order = calls.map((c) => `${c.method} ${c.path}`)
    expect(order.lastIndexOf('GET /api/auth/state')).toBeGreaterThan(
      order.indexOf('POST /api/passkey/register'),
    )
    expect(lockState.device?.passkey).toBe(true)
    // Still the app, not "Can't reach" or /login.
    expect(wrapper.find('[data-test=sidebar]').exists()).toBe(true)
  })

  it('asks for the password after a minute', async () => {
    answer(
      'POST /api/passkey/register/options',
      error(400, 'PASSWORD_REQUIRED', 'Enter your password to set up fingerprint unlock.'),
      OPTIONS,
    )
    answer('POST /api/passkey/register', { status: 204 })
    await signInOn()
    await setUpButton().trigger('click')
    await settle()
    expect(credentials.create).not.toHaveBeenCalled()
    expect(title()).toBe('Enter your password to set up fingerprint unlock')
    const input = wrapper.get('[data-test=passkey-prompt-password]')
    expect(input.attributes('type')).toBe('password')
    expect(input.attributes('autocomplete')).toBe('off')
    expect(document.activeElement).toBe(input.element)
    expect(wrapper.get('label[for=passkey-prompt-password]').text()).toBe('Password')
    // The core's PASSWORD_REQUIRED is not shown as an error: the title says it.
    expect(shown()).toBe('')

    await input.setValue('the password')
    await wrapper.get('#passkey-prompt-form').trigger('submit')
    await settle()
    expect(bodyOf('/api/passkey/register/options')).toEqual({ password: 'the password' })
    expect(credentials.create).toHaveBeenCalledTimes(1)
    expect(bodyOf('/api/passkey/register')).toEqual({ credential: CREATED_JSON })
    expect(dialog().exists()).toBe(false)
    expect(lockState.device?.passkey).toBe(true)
  })

  it('a cancelled setup can be tried again', async () => {
    answer('POST /api/passkey/register/options', OPTIONS)
    answer('POST /api/passkey/register', { status: 204 })
    createAnswers({ reject: cancelled() }, { reject: new TypeError('nope') }, CREATED)
    await signInOn()
    await setUpButton().trigger('click')
    await settle()
    expect(shown()).toBe("Couldn't set up fingerprint unlock. Try again.")
    expect(shown()).toBe(texts.passkeySetupFailed)
    expect(sent('/api/passkey/register')).toHaveLength(0)
    expect(setUpButton().attributes('disabled')).toBeUndefined()

    // Any failure of the browser's window says the same.
    await setUpButton().trigger('click')
    await settle()
    expect(shown()).toBe(texts.passkeySetupFailed)

    await setUpButton().trigger('click')
    await settle()
    expect(sent('/api/passkey/register')).toHaveLength(1)
    expect(dialog().exists()).toBe(false)
  })

  it("shows the core's message", async () => {
    const failures = [
      error(400, 'PASSKEY_INVALID', "Couldn't set up fingerprint unlock. Try again."),
      error(400, 'PASSKEY_EXPIRED', 'That took too long. Try again.'),
      error(400, 'PASSKEY_UNSUPPORTED', "This device's fingerprint unlock isn't supported."),
    ]
    answer('POST /api/passkey/register/options', OPTIONS)
    answer('POST /api/passkey/register', ...failures, { status: 204 })
    await signInOn()
    for (const failure of failures) {
      await setUpButton().trigger('click')
      await settle()
      expect(shown()).toBe(failure.body.error.message)
      expect(dialog().exists()).toBe(true)
    }

    // With the password: a wrong one says how many tries are left, and empties the field.
    answer(
      'POST /api/passkey/register/options',
      error(400, 'PASSWORD_REQUIRED', 'Enter your password to set up fingerprint unlock.'),
      error(401, 'WRONG_PASSWORD', 'Wrong password. 4 attempts left.'),
    )
    await setUpButton().trigger('click')
    await settle()
    const input = wrapper.get('[data-test=passkey-prompt-password]')
    await input.setValue('not it')
    await wrapper.get('#passkey-prompt-form').trigger('submit')
    await settle()
    expect(shown()).toBe('Wrong password. 4 attempts left.')
    expect((input.element as HTMLInputElement).value).toBe('')
    // Still signed in.
    expect(wrapper.find('[data-test=sidebar]').exists()).toBe(true)
  })
})
